"use strict";
// Sessions' fleet-state half: each session's
// card, the folded facts card above an open transcript, and the last day's fold under the
// table. It reads what fleet-state.timer writes, `state.json` and `watch.log`,
// through /api/watch; nothing is judged here.

const WATCH_HOURS = 24;
// Fields that move on almost every tick and drown the stage changes; the feed hides lines that
// change only these until "all changes" is on.
const NOISY = ["sync", "tree"];
const wst = { data: null, err: null, allChanges: false, ended: false, open: {} };

// watch.log targets carry no tmux server ("dotfiles:2"); state.json's do ("hub/dotfiles:2").
const shortTarget = (t) => String(t).split("/").pop();
// watch.log times are the host's local time, as written by `date '+%Y-%m-%d %H:%M'`.
const logTime = (ts) => new Date(ts.replace(" ", "T")).getTime();

// /api/watch's answer, taken by each tab that reads it (Sessions, Log's Changes): the buckets'
// colours are the state's vocabulary. A failed re-read keeps the last answer and says why.
function watchTake(p) {
  if (p.data !== undefined) { wst.data = p.data; setBuckets(wst.data.state && wst.data.state.vocab && wst.data.state.vocab.buckets); }
  wst.err = p.err;
}

function sessionsOf() {
  const s = wst.data && wst.data.state;
  return s && Array.isArray(s.sessions) ? s.sessions : [];
}

// A session's closed time by what it waited on (fleet-states.md). The line under the bar carries
// the numbers, in the bar's order, so the colours are only a shape to scan.
const TIME_PARTS = [["work", "work_min", "var(--c1)"], ["gate", "gate_min", "var(--c5)"], ["test", "test_min", "var(--c6)"], ["jobs", "jobs_min", "var(--c2)"], ["you", "human_min", "var(--c3)"], ["parked", "parked_min", "var(--c4)"]];

function timeUse(t) {
  const parts = TIME_PARTS.map(([label, key, color]) => ({ label, color, min: (t && t[key]) || 0 })).filter((p) => p.min);
  const total = parts.reduce((n, p) => n + p.min, 0);
  if (!total) return "";
  const bar = parts.map((p) => `<span style="width:${((p.min / total) * 100).toFixed(1)}%;background:${p.color}" title="${p.label} ${dur(p.min)}"></span>`).join("");
  return `<div class="tbar">${bar}</div><div class="wn">${parts.map((p) => `${p.label} ${dur(p.min)}`).join(", ")}</div>`;
}

function prList(prs, now) {
  if (!(prs || []).length) return "";
  const merged = prs.filter((p) => p.state === "MERGED");
  const last = Math.max(0, ...merged.map((p) => Date.parse(p.merged_at) || 0));
  const items = prs.map((p) => [`<a href="https://github.com/${esc(p.repo)}/pull/${esc(p.number)}" target="_blank" rel="noopener">${esc(p.repo)}#${esc(p.number)}</a>`, esc((p.state || NO_DATA).toLowerCase())]);
  return fold("", `${merged.length}/${prs.length} PRs merged${last ? `, last ${dur((now - last) / 60e3)} ago` : ""}`, tblRec(items));
}

function card(s, now) {
  const pr = s.pr && s.pr !== "-" ? `PR #${esc(s.pr)}${s.pr_state ? " " + esc(s.pr_state.toLowerCase()) : ""}${s.ci ? ` <b class="ci ${esc(s.ci.toLowerCase())}">${esc(s.ci)}</b>` : ""}` : "no PR";
  const git = [s.ahead ? `ahead ${s.ahead}` : "", s.behind ? `behind ${s.behind}` : "", s.dirty ? `${s.dirty} dirty` : "", s.conflicts ? "<b class=\"ci fail\">conflicts</b>" : ""].filter(Boolean).join(", ");
  const phases = s.phases_total ? `<span class="kv">phases ${meter(s.phases_done / s.phases_total, "var(--b-done)")} ${s.phases_done}/${s.phases_total}</span>` : "";
  const blockers = (s.blockers || []).length ? fold("", `${s.blockers.length} reason(s)`, tblRec(s.blockers.map((b) => [esc(b)]))) : "";
  return `
    <div class="wcard" data-sid="${esc(s.session_id || "")}" data-t="${esc(s.target)}" style="--c:${bucketColor(s.bucket)}">
      <div class="wh"><span class="chip" style="--c:${bucketColor(s.bucket)}">${esc(pillWord(s.bucket))}</span><span class="wt" title="${esc(s.target)}">${esc(clip(shortTarget(s.target), 34))}</span></div>
      ${s.topic ? `<div class="wtask">${esc(s.topic)}</div>` : ""}
      <div class="wm">${esc(s.branch || "-")}, ${pr}${git ? ", " + git : ""}</div>
      <div class="wf">${esc((s.bucket === "WORKING" && s.doing) || s.reason || s.fact || "")}</div>
      ${timeUse(s.time)}
      <div class="wk">
        <span class="kv">ctx ${s.context_window ? `${meter((s.context_tokens || 0) / s.context_window, "var(--accent)")} ${kfmt(s.context_tokens)} of ${kfmt(s.context_window)}` : kfmt(s.context_tokens)}</span>
        ${phases}
        <span class="kv">idle ${dur(s.idle_min)}</span><span class="kv">open ${dur(s.age_min)}</span>
        ${s.compactions ? `<span class="kv">compactions ${esc(s.compactions)}</span>` : ""}
      </div>
      ${s.next_phase ? `<div class="wn">next: ${esc(s.next_phase)}</div>` : ""}
      ${s.said ? `<div class="wn" title="${esc(s.said)}">said: ${esc(s.said)}</div>` : ""}
      ${prList(s.prs, now)}
      ${blockers}
    </div>`;
}

function feed(now) {
  const t0 = now - WATCH_HOURS * 3600e3;
  const rows = wst.data.transitions
    .filter((t) => logTime(t.ts) >= t0)
    .filter((t) => wst.allChanges || t.kind !== "change" || t.fields.some((f) => !NOISY.includes(f)))
    .reverse();
  if (!rows.length) return '<div class="empty">No changes in the last day.</div>';
  return rows.slice(0, LOG_ROWS).map((t) => {
    let what = esc(t.text);
    if (t.kind === "change" && t.to) what = `<span class="chip sm" style="--c:${bucketColor(t.from)}">${esc(pillWord(t.from))}</span> -&gt; <span class="chip sm" style="--c:${bucketColor(t.to)}">${esc(pillWord(t.to))}</span> ${esc(t.text.replace(/stage \S+ -> \S+,? ?/, ""))}`;
    if (t.kind === "new") what = `new <span class="chip sm" style="--c:${bucketColor(t.to)}">${esc(pillWord(t.to))}</span> ${esc(t.text.replace(/^new: \S+ ?/, ""))}`;
    return `<div class="fr"><span class="ft">${esc(t.ts.slice(11))}</span><span class="fg" title="${esc(t.target)}">${esc(clip(t.target))}</span><span class="fw">${what}</span></div>`;
  }).join("") + older(rows.length - LOG_ROWS);
}

// Log's Changes section: fleet-state's transitions over the last day, newest first.
function renderLogChanges() {
  const el = $("log-changes");
  if (!wst.data) { el.innerHTML = readPanel(wst.err, "Loading."); return; }
  paint(el, stalePanel(wst.err) + `<div class="ovbar"><label class="tog"><input type="checkbox" data-all${wst.allChanges ? " checked" : ""}> sync and tree too</label></div><div class="panel feed whole">${feed(Date.now())}</div>`);
}
$("log-changes").addEventListener("change", (e) => {
  if (e.target.matches("[data-all]")) { wst.allChanges = e.target.checked; renderLogChanges(); }
});

// The open session's fleet-state line above its transcript, with a link to the page that holds the
// whole card (the page draws `card` itself, so the facts are drawn once).
function renderFacts() {
  const el = $("facts");
  const s = st.sel && st.view !== "page" && sessionsOf().find((x) => (x.session_id && x.session_id === st.sel.session) || x.target === st.sel.target);
  el.hidden = !s;
  if (!s) return;
  const pr = s.pr && s.pr !== "-" ? ` PR #${esc(s.pr)}${s.ci ? ` <b class="ci ${esc(s.ci.toLowerCase())}">${esc(s.ci)}</b>` : ""}` : "";
  const ph = s.phases_total ? `, ${s.phases_done}/${s.phases_total} phases` : "";
  const eta = s.eta ? `, eta ${esc(s.eta)}` : "";
  paint(el, `<div class="facts-line"><span class="chip" style="--c:${bucketColor(s.bucket)}">${esc(pillWord(s.bucket))}</span> ${esc(s.topic || s.reason || "")}<span class="muted">${pr}${ph}${eta}</span> ` +
    `<button class="btn sm" data-page>Session page</button></div>`, wst.open);
}
$("facts").addEventListener("click", (e) => { if (e.target.closest("[data-page]")) setView("page"); });

// The folds under the table: how old the state is and the last day's swimlanes, shut to one line
// with its lane count so the table's rows come first. The shepherd is
// its own inner tab (shepherd.js); the change feed, the rundowns and the ranked sessions are Log's.
function overviewFolds() {
  if (!wst.data) return '<div class="empty">Loading the overview.</div>';
  const state = wst.data.state;
  const now = Date.now();
  let html = "";
  if (!state) html += '<div class="empty">No fleet state yet: fleet-state.timer has not written ~/.local/state/fleet/state.json.</div>';
  else {
    const { t0, until, lanes } = wst.data.lanes;
    const keep = lanes.filter((l) => wst.ended || !l.gone);
    const ended = lanes.length - lanes.filter((l) => !l.gone).length;
    const age = state.generated_at ? Math.round((now - new Date(state.generated_at).getTime()) / 60e3) : null;
    // The state's age is a fact in the lanes' bar; a source it could not read is a warn line.
    const unread = (state.unreadable || []).length ? `<div class="cline warn">${NOT_READ}: ${esc(state.unreadable.join(", "))}</div>` : "";
    // The unread warn stays outside the shut fold, so it is seen.
    html += unread + ovFold("lanes", `Last ${Math.round((until - t0) / 3600e3)}h`, `<div class="ovbar">${legend(BUCKETS.map((b) => [b, bucketColor(b)]))}<label class="tog"><input type="checkbox" data-ended${wst.ended ? " checked" : ""}> ended sessions (${ended})</label>` +
      `<span class="muted"><b>state</b> ${age == null ? "?" : dur(age) + " old"}</span></div>` +
      `<div class="panel">${swimlanes(keep.map((l) => ({ label: l.target, sub: l.gone ? "gone" : "", dim: !!l.gone, segs: l.segs.map((g) => ({ ...g, title: `${g.key} ${g.span}` })) })), t0, until, bucketColor)}</div>`, keep.length, true);
  }
  return html;
}

// Log's Ranked sessions: the week's outcome rows worst first, by agentctl-session-outcomes'
// friction score, on the shared table (hub_core::outcomes `Ranked` is a table::Row; view keys
// `kq`, `ks`, `ksort`, `kdir`, `kpg`). The list is read when the section opens and a card when its
// row is clicked (rule 10); the rows change once a night, so nothing re-reads them on its own.
const RANKED_COLS = { friction: ["friction", "n", true], session: ["session"], project: ["project"], wall: ["wall", "n"], cost: ["cost", "n", true], prs: ["PRs", "n"], why: ["why"] };
const ost = { open: null, cards: {} };
const rkt = tblTab({
  tab: "log", id: "ranked", el: "log-ranked", pre: "k", api: "/api/outcomes", wait: "Loading.",
  shown: () => logShows("ranked"), hint: "search, or project:dotfiles",
  body: (t) => rankedBody(t.data),
});
async function loadCard(sid) {
  try { ost.cards[sid] = await query(`/api/outcomes/card?sid=${encodeURIComponent(sid)}`); } catch (e) { ost.cards[sid] = e.message; }
  rkt.render();
}
function rankedBody(d) {
  if (!d.rows.length) return `<div class="empty">${d.table.total ? "No session matches." : "No session with friction in the last 7 days."}</div>`;
  return tblPanel(tblHead(d.table, RANKED_COLS), d.rows.map((r) => {
    // null: a pruned transcript, PRs unknown (not 0)
    const prs = r.prs_merged == null ? "-" : `${r.prs_merged}/${r.prs_merged + r.prs_open + r.prs_closed_unmerged}`;
    const open = ost.open === r.session_id;
    const card = open ? `<tr><td colspan="7" class="wrap"><pre class="joblog">${ost.cards[r.session_id] == null ? "Loading the card." : esc(ost.cards[r.session_id])}</pre></td></tr>` : "";
    return `<tr class="click" data-sid="${esc(r.session_id)}"><td class="n">${r.friction}</td><td>${esc(shownFull(r.title).slice(0, 60))} <span class="muted">${esc(r.session_id.slice(0, 8))}</span></td><td>${esc(r.project)}</td>` +
      `<td class="n">${r.duration_s == null ? "-" : dur(r.duration_s / 60)}</td><td class="n">${usd(r.cost_usd)}</td><td class="n">${prs}</td><td class="wrap">${esc(shownFull(r.why))}</td></tr>${card}`;
  }));
}
// Read when the section opens, and again when a link changed the view while it sat unread; the
// rows change once a night (its ready event marks them stale), so age alone never re-reads them.
const rkQ = tblReads(rkt, { shown: () => logShows("ranked") && $("sec-ranked").open, stale: Infinity });
$("sec-ranked").addEventListener("toggle", (e) => { if (e.target.open && logShows("ranked")) rkQ.show(); });
$("log-ranked").addEventListener("click", (e) => {
  const row = e.target.closest("tr[data-sid]");
  if (!row) return;
  const sid = row.dataset.sid;
  ost.open = ost.open === sid ? null : sid;
  if (ost.open && ost.cards[sid] == null) loadCard(sid); else rkt.render();
});
LOG_PARTS.push({ sec: "ranked", show: rkQ.show, onEvent: rkQ.onEvent });

// An overview section, open until the reader folds it, or with `shut` shut until the reader opens it;
// the fold is remembered across re-renders by its key. title is text, n the count its summary shows.
const ovFold = (k, title, body, n, shut) =>
  fold("ovsec", secHead("", title, n), body, { k, open: shut ? wst.open[k] === true : secOpen(wst.open, k) });

$("scroll").addEventListener("change", (e) => {
  if (st.sel) return;
  if (e.target.matches("[data-ended]")) wst.ended = e.target.checked;
  sst.render();
});
// fleet-state writes every minute: Changes reads again on its event while it shows.
const watchLogQ = queryTab("log", { shown: () => logShows("changes"), reads: () => ["/api/watch"], got: watchTake, draw: renderLogChanges, kinds: ["watch"] });
LOG_PARTS.push({ sec: "changes", show: watchLogQ.show, onEvent: watchLogQ.onEvent });
