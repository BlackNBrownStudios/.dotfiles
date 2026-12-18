"use strict";
// The Alerts tab: what is firing, who owns its fix, what fired lately and every watch, from
// /api/alerts (hub_core::alerts, which joins Prometheus, the watches' state files, fleet-bench
// reds and the agent-notify ledger). The page is the layout's inner tabs (hub_core::layout, app.js
// INNER_TABS): the strip, Health pinned under it, then Firing, Fixes, Watches and History, each
// label counted by the reader (`strip`). Firing, Fixes, Watches, History and the spooled pages are
// each the shared table (table.js), so the server filters, sorts and pages them; a firing row
// opens what the watch checks, where, what to do and its last probe output, and a rule firing in
// many places opens its alerts, read for that row alone (`alertFull`). A source that could not
// be read is an error line, never an empty section.
// Sentinel's and the pager's controls are rows of hub_core::action_table, posted to /api/action:
// Recheck and Resolve on each watch and each firing watch, Recheck tripped and Run a pass on
// Watches, and on History the pages ntfy has not taken (`agent-notify pending`) with Resend now.
// A watch's Pause and Quarantine post their own routes (/api/alerts/{watch,quarantine,unquarantine}).

// A watch's state change and a queue change push (main.rs classify); Prometheus does not, so the
// open tab also re-reads on its rules' cadence, as Infra does.
const ALERTS_REFRESH_MS = 60e3;
const ALERT_COLS = { sev: ["sev"], what: ["what"], project: ["project"], system: ["system"], source: ["source"], since: ["since", "n"], owner: ["owner"], state: ["state"] };
// Each section's fold, kept across the redraw on every read; a section with no entry is open.
const alertsOpen = {};
// Five tables share the tab, so each one's view keys carry its prefix in the URL and in
// /api/alerts: Fixes' `f` (fq, fs, fpg), Watches' `w`, History's `h` and the spooled pages' `p`;
// Firing came first and keeps the plain ones, so links to it stay valid.
const FIX_PRE = "f", WATCH_PRE = "w", HIST_PRE = "h", PEND_PRE = "p";
// One read draws them all: Firing's tblTab reads and paints the page, the others draw after it.
const alst = tblTab({
  tab: "alerts", id: "al", el: "alerts", api: "/api/alerts", hint: "search, or project:dotfiles system:fleet source:sentinel state:no owner",
  open: () => alertsOpen,
  lead: () => innerStrip("alerts") + pageHead("", "Alerts"),
  params: (p) => { for (const pre of [FIX_PRE, WATCH_PRE, HIST_PRE, PEND_PRE]) for (const [k, v] of tblParams(st.views.alerts, pre)) p.set(k, v); },
  head: (t) => alertsHead(t.data), wrap: (html) => innerWrap("alerts", "firing", alertsFold("firing", "Firing", alst.data?.counts?.firing, toneClass(alst.data?.tone), html)),
  body: (t) => alertsBody(t.data),
  draw: (html) => paint($("alerts"), html + fixT.html() + watT.html() + hisT.html(), alertsOpen),
});
// A table of the tab past Firing: its view rides Firing's read, and the tab paints it.
const alertsTable = (id, pre, hint, key, wrap, body) => tblTab({
  tab: "alerts", id, el: "alerts", pre, hint, open: () => alertsOpen, refresh: () => alst.refresh(), render: () => alst.render(),
  table: () => alst.data?.[key], wrap: (html) => wrap(alst.data, html), body: () => body(alst.data),
});
const fixT = alertsTable("al-f", FIX_PRE, "search, or outcome:fixing project:dotfiles", "fixes_table", alertsFixes, fixesBody);
const watT = alertsTable("al-w", WATCH_PRE, "search, or project:dotfiles system:fleet severity:high", "watches_table", alertsWatches, watchesBody);
const hisT = alertsTable("al-h", HIST_PRE, "search, or verb:tripped", "history_table", (d, html) => alertsHistory(d, html), historyBody);
// Drawn inside History, above its table, only while a page waits (alertsPending).
const pendT = alertsTable("al-p", PEND_PRE, "search, or priority:high", "pending_table", (d, html) => `<div data-tbl="${PEND_PRE}">${html}</div>`, pendingBody);
// A search or dropdown in use in one table keeps its focus: only that table repaints around it,
// and the others redraw, so a search in one never leaves the others stale (Home's renderHome).
const alertsPaint = alst.render;
alst.render = () => {
  // A PR being typed into Resolve, or a quarantine's reason, keeps its box: the next read after it loses focus draws.
  const typing = document.activeElement;
  if (typing?.hasAttribute?.("data-al-pr") || typing?.dataset?.wf === "qWhy") return;
  const all = [alst, fixT, watT, hisT, ...(alst.data?.pending_table?.total ? [pendT] : [])], busy = all.find((t) => t.repaint());
  if (!busy) { alertsPaint(); return; }
  for (const t of all) if (t !== busy) t.redraw();
};

// A section as a fold, open unless the human folded it. The id is the `#alerts/<id>` anchor;
// title, its count n and its level make the head.
function alertsFold(k, title, n, level, inner) {
  const on = alertsOpen[k] ?? true;
  return fold("sec-d", secHead("", title, n, level), inner, { k, id: `sec-${k}`, open: on });
}

// The tab's tone as its head words it, hub_core::alerts::head_word by tone in lower case, written
// by agent-web's `the_mirrored_declarations_are_what_hub_core_writes`; a health chip says
// hub_core's word for its tone (TONE_WORD).
const ALERT_WORD = { "ok": "none firing", "warn": "warn", "bad": "firing", "neutral": NO_DATA };
// Source, what and where: one Alertmanager rule fires once per place, under one summary.
const alertKey = (a) => `${a.source}|${shownFull(a.what)}|${a.place}`;

// The inner tabs, the tab's level, then each source it could not read, the action table included
// (every Recheck, Resolve and Flush button needs it). When it was read is a fact in Health's box.
function alertsHead(d) {
  const tone = d.tone || "neutral";
  let html = innerStrip("alerts", [], d.strip) + pageHead("", "Alerts", null, cchip(toneClass(tone), ALERT_WORD[tone]), tone);
  html += abErr() + errPanels(d.errors);
  // A pulse line raises the head only when it is amber or red: its no data is a fact in the box.
  const chips = d.health || [], lines = d.pulse || [], is = (t) => (c) => c.tone === t;
  const worst = chips.some(is("bad")) || lines.some(is("bad")) ? "bad" : chips.some((c) => c.tone !== "ok") || lines.some(is("warn")) ? "warn" : "";
  return html + innerWrap("alerts", "health", alertsFold("health", "Health", chips.length || null, worst, alertsHealthChips(d)));
}

// Health's head lines, hub_core::alerts::pulse: ntfy, agents and ci, each its level and why.
const alertsPulse = (d) => (d.pulse || []).map((l) =>
  `<div class="cline" data-pulse="${esc(l.name)}">${cchip(toneClass(l.tone), `${esc(l.name)} ${TONE_WORD[l.tone] || NO_DATA}`)} <span class="muted" title="${esc(shownFull(l.why))}">${esc(l.why?.text || "")}</span></div>`).join("");

// The pulse lines, then every domain with its hue, the not-green ones first, on one line: it says
// what is not green, so no row per component repeats it.
function alertsHealthChips(d) {
  const chips = d.health || [], read = `<div class="cline"><b>read</b> ${d.at ? clock(d.at * 1e3) : "-"}</div>`;
  if (!chips.length) return `<div class="panel">${alertsPulse(d)}<div class="cline muted">No health: Prometheus did not answer.</div>${read}</div>`;
  const rank = { bad: 0, warn: 1, neutral: 2, ok: 3 };
  const line = [...chips].sort((a, b) => rank[a.tone] - rank[b.tone]).map((c) => cchip(toneClass(c.tone), `${esc(c.name)} ${TONE_WORD[c.tone]}`)).join(" ");
  return `<div class="panel">${alertsPulse(d)}<div class="cline">${line}</div>${read}</div>`;
}

function alertRow(a) {
  const open = alertKey(a) === alst.sel;
  const owner = a.owner_href ? `<a href="${esc(a.owner_href)}">${esc(a.owner)}</a>` : esc(a.owner);
  const row = `<tr class="jr${open ? " sel" : ""}" data-key="${esc(alertKey(a))}">` +
    `<td>${statePill(a.sev, a.sev_level)}</td><td class="wrap">${esc(shownFull(a.what))}${alertCount(a)}</td>` +
    `<td class="muted">${esc(a.project || "-")}</td><td class="muted">${esc(a.system || "-")}</td><td class="muted">${esc(a.source)}</td><td class="n">${a.since ? ago(a.since) : "-"}</td><td class="wrap">${owner}</td>` +
    `<td>${statePill(a.state, a.state_level)}</td></tr>`;
  return open ? row + alertDetail(a) : row;
}

// An Alertmanager rule beside its name: its one alert's summary, or how many alerts it has.
function alertCount(a) {
  if (a.alerts > 1) return ` <span class="muted">(${a.alerts} alerts)</span>`;
  const one = shownFull(a.page);
  return one && one !== shownFull(a.what) ? ` <span class="muted">${esc(one)}</span>` : "";
}

// An opened row's words and a rule's alerts are their own read, /api/alerts/row (the list sends
// what the tables draw), made once per row and list read: { row } once one landed (row null when it
// stopped firing), { err } when the first failed, else null while it reads.
function alertFull(a) {
  const path = `/api/alerts/row?${new URLSearchParams({ source: a.source, what: shownFull(a.what), place: a.place })}`, ask = `${path}@${alst.data?.at}`;
  if (alst.asked !== ask) {
    alst.asked = ask;
    query(path, { stale: 0 }).then(() => alst.render(), () => alst.render());
  }
  // A re-read after the list's keeps the last words on the open row until it lands.
  const got = queryPeek(path);
  if (got?.data && got.path === path) return { row: got.data.row };
  return got?.err && got.errPath === path && !got.fetching ? { err: got.err } : null;
}

function alertDetail(a) {
  const got = alertFull(a), full = got?.row;
  const said = !got ? `<div class="muted">Reading...</div>` : got.err ? errPanel(got.err) : full ? "" : `<div class="muted">No longer firing.</div>`;
  if (a.alerts) return alertPages(full || a, said);
  const pr = a.pr_url ? `<div class="cline"><a href="${esc(a.pr_url)}" target="_blank" rel="noopener">Open the fix PR</a></div>` : "";
  const acts = a.source === "sentinel" ? alWatchActs(shownFull(a.what), prRef(a.pr_url)) : "";
  const f = full || {}, ev = f.evidence ? `<pre class="joblog">${esc(f.evidence)}</pre>` : "";
  const none = !full || shownFull(f.about) || f.place || shownFull(f.action) || ev ? "" : `<div class="muted">No watch file says more: ${esc(a.source)} reports only that it is red.</div>`;
  return `<tr class="wdet"><td colspan="8"><div class="sdet">` + said + kvLine("What it checks", esc(shownFull(f.about))) + kvLine("Where", esc(a.place)) +
    kvLine("What to do", esc(shownFull(f.action))) + holdRelease(a) + pr + acts + ev + none + `</div></td></tr>`;
}

// A standing hold's one control (hub_core::action_table `hold-release`): its row's text names it.
// The row's `what` is "hold <resource>" (hub_core::alerts `hold_rows`).
const holdOf = (a) => (a.source === "hold" ? shownFull(a.what).replace(/^hold /, "") : "");
function holdRelease(a) {
  const r = holdOf(a);
  if (!r) return "";
  const said = alst.rel?.key === alertKey(a) && alst.rel.err ? errPanel(alst.rel.err) : "";
  return `<div class="cline"><button class="btn sm" data-hrel="${esc(r)}"${pendingAttrs(`hold:${r}`)}>Release</button></div>${said}`;
}

// Release, through mutate: the hold's row leaves the table in the click (its read takes 15 s and
// more, so the page does not wait for it), and a refusal puts the row back with the reason under it.
function holdGo(btn, key) {
  const r = btn.dataset.hrel;
  alst.rel = null;
  return mutate({
    action: "hold-release", params: { target: r }, ask: `Release the hold on ${r}? Its work is done.`, pending: btn.dataset.pending,
    patch: { "/api/alerts": (d) => alDrop(d, key) }, invalidates: ["/api/alerts"],
    say: (m) => { alst.rel = { key, err: m }; alst.render(); },
  });
}
// The answer with the firing row `key` taken off (a copy, mutate's patch), or undefined to leave it.
function alDrop(d, key) {
  if (!d || !Array.isArray(d.rows)) return undefined;
  const rows = d.rows.filter((a) => alertKey(a) !== key);
  if (rows.length === d.rows.length) return undefined;
  return { ...d, rows, counts: { ...d.counts, firing: Math.max(0, (d.counts?.firing || 1) - 1) } };
}

function alertsBody(d) {
  const t = d.table, rows = d.rows || [];
  return rows.length
    ? tblPanel(tblHead(t, ALERT_COLS), rows.map(alertRow))
    : `<div class="panel">${t.total ? "No firing row matches." : "Nothing is firing."}</div>`;
}

// An opened rule: what its alerts all say (hub_core::alerts::am_rows), then each place it fires,
// worst first, with the description and what to do that are that alert's own. `said` is the
// row read's state while its alerts are not in yet.
function alertPages(a, said) {
  const own = (p) => [!shownFull(a.about) && shownFull(p.about), !shownFull(a.action) && shownFull(p.action)].filter(Boolean).map((t) => `<div class="muted">${esc(t)}</div>`).join("");
  const rows = (a.pages || []).map((p) => `<tr><td>${statePill(p.sev, p.sev_level)}</td><td class="wrap">${esc(shownFull(p.what))}${own(p)}</td>` +
    `<td class="wrap muted">${esc(p.place || "-")}</td><td class="n">${p.since ? ago(p.since) : "-"}</td></tr>`).join("");
  return `<tr class="wdet"><td colspan="8"><div class="sdet">` + said + kvLine("What it checks", esc(shownFull(a.about))) + kvLine("What to do", esc(shownFull(a.action))) +
    (rows ? tblTable(`<tr><th data-role="glance">sev</th><th data-role="lead">alert</th><th>where</th><th class="n" data-role="glance">since</th></tr>`, rows) : "") + `</div></td></tr>`;
}

// Fixes: each red the triage queued as a fix in the window, open worst first; the table opens on
// the open ones (hub_core::reds, `Row for Red`) and its settled tile shows the rest.
const FIX_LEVEL_COLOR = { bad: "var(--b-needs)", warn: "var(--b-stalled)", ok: "var(--b-done)", neutral: "var(--b-working)" };
const FIX_COLS = { outcome: ["outcome"], row: ["row"], red: ["red"], project: ["project"], queued: ["queued", "n"] };
// A fix's row: its outcome, its ticket (the board row id), the red with the run, session, PR and
// CI pages hub-core's `Red::links` names, its project and age.
function alertsFixRow(r) {
  const links = r.links || [], ticket = links.find((l) => l.what === "row");
  const rest = links.filter((l) => l !== ticket).map((l) => `<span class="by">${l.what === "ci" ? "" : esc(l.what) + " "}${tblLink(l.href, shownFull(l.text))}</span>`).join("");
  // Each PR that names no repo (a bare number) has no page, so it stays as its label.
  const bare = (r.pr || "").split(/[\s,]+/).filter((t) => t && !/^https?:/.test(t) && !t.includes("/")).map((t) => `<span class="by">PR ${esc(t)}</span>`).join("");
  return `<tr><td><span class="chip sm" style="--c:${FIX_LEVEL_COLOR[r.level] || "var(--c-other)"}">${esc(pillWord(r.outcome))}</span></td>` +
    `<td>${ticket ? tblLink(ticket.href, shownFull(ticket.text)) : "-"}</td><td class="wrap">${esc(r.red)}${rest}${bare}</td><td class="muted">${esc(r.project || "-")}</td><td class="n">${r.queued ? ago(r.queued) : "-"}</td></tr>`;
}

function fixesBody(d) {
  const t = d.fixes_table, rows = d.fix_rows || [];
  if (rows.length) return tblPanel(tblHead(t, FIX_COLS), rows.map(alertsFixRow));
  const none = !t.total ? "No red was queued as a fix this week." : t.q || t.state ? "No fix matches." : "No fix is open.";
  return `<div class="panel muted">${none}</div>`;
}

function alertsFixes(d, html) {
  const failed = (d.errors || []).some((e) => errText(e).startsWith("fleet-bench reds:"));
  const inner = failed ? errPanel(`${NOT_READ}: the fixes.`, { card: true }) : `<div data-tbl="${FIX_PRE}">${html}</div>`;
  return innerWrap("alerts", "fixes", alertsFold("fixes", "Fixes", failed ? null : d.counts.fixes_open, failed ? "bad" : "", inner));
}

// History: Sentinel's pages of the window, newest first; every sender's are on Log's Actions. The
// head counts the window, the table the pages the reader kept.
const HIST_COLS = { when: ["when", "n"], verb: ["verb"], text: ["text"] };
function historyBody(d) {
  const t = d.history_table, rows = d.history || [], older = d.counts.history_older;
  const more = older ? `<div class="muted more">+${older} older on <a href="${hrefTo("section", "log/actions")}">Log</a></div>` : "";
  return (rows.length ? tblPanel(tblHead(t, HIST_COLS), rows.map((a) =>
    `<tr><td class="n">${stamp(a.at)}</td><td class="muted">${esc(a.verb)}</td><td class="wrap">${esc(shownFull(a.text))}</td></tr>`))
    : `<div class="panel muted">${t.total ? "No page matches." : "No alert paged this week."}</div>`) + more;
}
const alertsHistory = (d, html) => innerWrap("alerts", "history",
  alertsFold("history", "History", d.counts.history + d.counts.history_older, "", alertsPending(d) + `<div data-tbl="${HIST_PRE}">${html}</div>`));

// The pages and clears agent-notify spooled because ntfy did not take them, oldest first, which
// Sentinel's loop resends on each pass; Resend now runs that flush at once. The line counts every
// waiting page, the table the ones its view keeps.
const PEND_COLS = { at: ["raised", "n"], priority: ["priority"], title: ["page"] };
function alertsPending(d) {
  const n = d.pending_table?.total || 0;
  if (!n) return alActMsg("flush", "");
  return `<div class="panel"><div class="set-row"><span class="warn">${n} page${n === 1 ? "" : "s"} waiting for ntfy</span> ${alActButton("flush", "")}</div>${alActMsg("flush", "")}</div>` + pendT.html();
}
function pendingBody(d) {
  const t = d.pending_table, rows = d.pending || [];
  return rows.length ? tblPanel(tblHead(t, PEND_COLS), rows.map((x) => `<tr><td class="n">${esc(x.at)}</td><td class="muted">${esc(x.priority)}</td><td class="wrap">${esc(shownFull(x.title))}</td></tr>`))
    : `<div class="panel muted">No page matches.</div>`;
}

// Watches: every one, tripped and failing first, the paused ones last (the reader's order). The
// state tiles say how many tripped or failed and filter to them, so the head is its title and count
// alone. A paused watch's state is the one it froze at; a quarantined one's carries "/Q".
const WATCH_COLS = { name: ["watch"], state: ["state"], severity: ["severity"], project: ["project"], system: ["system"], since: ["since", "n"], lastrun: ["last run", "n"], place: ["where"], quarantine: ["quarantine"] };
function watchesBody(d) {
  const t = d.watches_table, rows = d.watches || [];
  return rows.length ? tblPanel(tblHead(t, WATCH_COLS),
    rows.map((w) => {
      const state = w.paused ? statePill(`paused (was ${w.state})`, "") : statePill(`${w.state}${w.quarantine ? "/Q" : ""}`, w.level);
      return `<tr><td>${esc(w.name)}${alWatchActs(w.name, "", true)}</td><td>${state}</td><td class="muted">${esc(w.severity || "-")}</td><td class="muted">${esc(w.project || "-")}</td><td class="muted">${esc(w.system || "-")}</td>` +
        `<td class="n">${when(w.since)}</td><td class="n">${when(w.lastrun)}</td><td class="wrap muted">${esc(w.place || "-")}</td><td class="wrap">${alWatchHold(w, d.quarantine_hours || [])}</td></tr>` + alWatchForm(w.name);
    }))
    : `<div class="panel muted">${t.total ? "No watch matches." : "No watch defined."}</div>`;
}
function alertsWatches(d, html) {
  const c = d.counts, look = d.strip?.watches || 0;
  // The head counts every watch; the tab's badge counts the ones that need a look (the strip's count).
  const held = [c.watches_paused ? `${c.watches_paused} paused` : "", c.watches_quarantined ? `${c.watches_quarantined} quarantined` : ""].filter(Boolean).join(", ");
  const said = (look ? `<div class="muted">${look} of ${c.watches} need a look: tripped, failing or new (the tab's badge)</div>` : "") + (held ? `<div class="muted">${held}</div>` : "");
  return innerWrap("alerts", "watches", alertsFold("watches", "Watches", c.watches, c.watches_tripped || c.watches_error ? "warn" : "", said + alertsSentinel() + `<div data-tbl="${WATCH_PRE}">${html}</div>`));
}

// ---- Sentinel's and the pager's controls: hub_core::action_table rows, each the CLI the human would run ----

// The one action waiting on its asks ("name:target") and how many it had (one in flight is
// mutating("al:<key>")), each action's last answer by that key, and the watch whose Resolve form is open with its PR draft.
const alAct = { ask: "", asks: 0, msg: {}, open: "", pr: "" };
const alActKey = (name, target) => `${name}:${target || ""}`;
// `OWNER/REPO#N` from a fix PR's page (GitHub's /pull/N, Forgejo's /pulls/N), to fill Resolve.
const prRef = (url) => { const m = /\/([^/]+\/[^/]+)\/pulls?\/(\d+)/.exec(url || ""); return m ? `${m[1]}#${m[2]}` : ""; };

// A row's button, or while it is being asked, the ask with a way out. Nothing until the table is read.
function alActButton(name, target, label = "") {
  const d = abRow(name), key = alActKey(name, target);
  if (!d) return "";
  const a = ` data-act="${esc(name)}" data-at="${esc(target || "")}"`;
  if (alAct.ask === key) {
    return `<span class="capask">${alAct.asks > 1 ? "Really?" : "Sure?"} <span class="muted">${esc(d.describe)}</span> <button class="btn sm primary"${a}>Yes</button> <button class="btn sm" data-al-keep>Keep it</button></span>`;
  }
  return `<button class="btn sm"${a} title="${esc(d.describe)}"${pendingAttrs(`al:${key}`)}>${esc(label || d.label)}</button>`;
}

// What the last run of this action said: its refusal, or what the CLI printed.
function alActMsg(name, target) {
  const m = alAct.msg[alActKey(name, target)];
  if (!m) return "";
  return m.ok ? `<pre class="joblog">${esc(m.text)}</pre>` : errPanel(m.text);
}

// Recheck and Resolve on one watch; Resolve opens its PR form (alWatchForm, or inline in a firing row).
// The open form is keyed by where it opened ("f:" a firing row, "w:" Watches), so one form is drawn.
function alWatchActs(name, pr, inTable = false) {
  if (!abRow("recheck")) return "";
  const at = `${inTable ? "w" : "f"}:${name}`, open = alAct.open === at;
  const resolve = open && !inTable ? alResolveForm(name) : open ? "" : `<button class="btn sm" data-al-open="${esc(at)}" data-pr="${esc(pr)}">${esc(abRow("resolve")?.label || "Resolve")}</button>`;
  const msgs = inTable ? "" : alActMsg("recheck", name) + alActMsg("resolve", name);
  return ` <span class="set-row">${alActButton("recheck", name)} ${resolve}</span>${msgs}`;
}

function alResolveForm(name) {
  return `<span class="set-row"><input type="text" data-al-pr value="${esc(alAct.pr)}" placeholder="owner/repo#N of the merged fix" maxlength="200"> ${alActButton("resolve", name)} <button class="btn sm" data-al-open="">Cancel</button></span>`;
}

// A watch's row in Watches: the open Resolve form and the last answers, under it.
function alWatchForm(name) {
  const body = (alAct.open === `w:${name}` ? alResolveForm(name) : "") + alActMsg("recheck", name) + alActMsg("resolve", name);
  return body ? `<tr class="wdet"><td colspan="${Object.keys(WATCH_COLS).length}">${body}</td></tr>` : "";
}

// Sentinel as a whole, over the Watches table.
function alertsSentinel() {
  if (!abRow("sentinel-run")) return "";
  return `<div class="panel"><div class="set-row"><b>Sentinel</b> ${alActButton("recheck", "", "Recheck tripped")} ${alActButton("sentinel-run", "")}</div>` +
    alActMsg("recheck", "") + alActMsg("sentinel-run", "") +
    `<div class="muted fold">The same verbs as <code>watch-companion-loop recheck</code>, <code>resolve NAME --pr OWNER/REPO#N</code> and <code>run</code>. Only the machine holding the fleet lease runs Sentinel.</div>` +
    `<div class="muted fold">A paused watch stays in its file and is skipped until it is resumed; it keeps the state it stopped at, so a tripped watch shows red again on resume if it still trips (<code>watch-companion-loop pause NAME</code>). A quarantine parks a red its owner has taken on: it counts as a warning, not red, until it ends or the watch reads OK, and covers only the reds it was taken on (<code>watch-companion-loop quarantine</code>, <code>unquarantine</code>).</div></div>`;
}

// ---- A watch's pause and quarantine: POST /api/alerts/{watch,quarantine,unquarantine} (hub_core::settings_live's checks) ----

// The watch whose quarantine form is open with its drafts, the pause waiting on its "Sure?", and each watch's last refusal.
const alHold = { qopen: "", qHours: "24", qWhy: "", ask: "", msg: {} };
const AL_HOLD_ROUTES = { pause: "watch", resume: "watch", quarantine: "quarantine", unquarantine: "unquarantine" };
const alHoldReq = (kind, name) => ({
  pause: () => ({ name, paused: true }),
  resume: () => ({ name, paused: false }),
  quarantine: () => ({ name, hours: Number(alHold.qHours), why: alHold.qWhy.trim() }),
  unquarantine: () => ({ name }),
})[kind]();
const alHoldPend = (kind, name) => `alw:${kind}:${name}`;

// One of a watch's buttons; Pause, which silences a check, asks a second click first.
function alHoldButton(kind, name, label) {
  const a = ` data-wk="${kind}" data-wn="${esc(name)}"`;
  if (kind === "pause" && alHold.ask === name) {
    return `<span class="capask">Sure? <button class="btn sm primary"${a} data-yes>Yes</button> <button class="btn sm" data-wkeep>Keep it</button></span>`;
  }
  return `<button class="btn sm"${a}${pendingAttrs(alHoldPend(kind, name))}>${label}</button>`;
}

// A watch's last cell: its quarantine (held by its owner until a time) or the form to take one
// (how long, and what the red waits on: the CLI refuses one with no reason), then Pause or Resume.
function alWatchHold(w, hours) {
  const q = w.quarantine, name = w.name;
  let held = "";
  if (q) held = `<span class="warn">until ${esc(q.until)} by ${esc(q.owner)}</span> <span class="muted">${esc(shownFull(q.why))}</span> ${alHoldButton("unquarantine", name, "End quarantine")}`;
  else if (w.can_quarantine && alHold.qopen !== name) held = `<button class="btn sm" data-wq="${esc(name)}">Quarantine</button>`;
  else if (w.can_quarantine) {
    held = `<span class="set-row"><label class="muted">for <select data-wf="qHours">${hours.map((n) => `<option value="${n}"${String(n) === alHold.qHours ? " selected" : ""}>${n < 48 ? `${n} hours` : `${n / 24} days`}</option>`).join("")}</select></label>` +
      `<input type="text" data-wf="qWhy" value="${esc(alHold.qWhy)}" placeholder="what the red waits on" maxlength="200">${alHoldButton("quarantine", name, "Quarantine")} <button class="btn sm" data-wq="">Cancel</button></span>`;
  }
  const pause = w.paused ? alHoldButton("resume", name, "Resume") : alHoldButton("pause", name, "Pause");
  const msg = alHold.msg[name] ? errPanel(alHold.msg[name]) : "";
  return `${held} ${pause}${msg}`;
}

// A pause or quarantine write: the button spins until it answers, then Alerts reads again (the
// server dropped its kept read: a pause renames a file and a quarantine writes the store, and
// neither pushes an event).
async function alHoldGo(kind, name) {
  const pending = alHoldPend(kind, name);
  if (mutating(pending)) return;
  const params = alHoldReq(kind, name);
  alHold.ask = ""; delete alHold.msg[name];
  alst.render();
  try {
    await mutate({ route: `/api/alerts/${AL_HOLD_ROUTES[kind]}`, params, pending, invalidates: ["/api/alerts"], throws: true });
    if (kind === "quarantine") { alHold.qopen = ""; alHold.qWhy = ""; }
  } catch (e) { alHold.msg[name] = e.message; }
  alst.render();
}

function alHoldClick(b) {
  if (b.hasAttribute("data-wkeep")) { alHold.ask = ""; alst.render(); return; }
  if (b.dataset.wq !== undefined) { alHold.qopen = b.dataset.wq; alHold.qWhy = ""; delete alHold.msg[b.dataset.wq]; alst.render(); return; }
  const kind = b.dataset.wk, name = b.dataset.wn || "";
  if (kind === "quarantine" && !alHoldReq(kind, name).why) { alHold.msg[name] = "Say what the red waits on."; alst.render(); return; }
  if (kind === "pause" && b.dataset.yes === undefined) { alHold.ask = name; alst.render(); return; }
  alHoldGo(kind, name);
}

// A control's run: busy until it answers, then what it printed or why it refused; Alerts reads
// again. The page asked already (alActButton), so a row that asks posts its confirm.
async function alActGo(name, target) {
  const key = alActKey(name, target), params = target ? { target } : {};
  if (mutating(`al:${key}`)) return;
  if (name === "resolve") params.pr = alAct.pr.trim();
  alAct.ask = ""; alAct.asks = 0; delete alAct.msg[key];
  alst.render();
  const r = await mutate({
    action: name, params, pending: `al:${key}`, ask: ACTION_ASKS[abRow(name)?.confirm] > 0 ? true : null,
    invalidates: ["/api/alerts"], say: (m) => { alAct.msg[key] = { ok: false, text: m }; },
  });
  if (r) {
    alAct.msg[key] = { ok: true, text: r.output || `${abRow(name)?.label || name}: done.` };
    if (name === "resolve") { alAct.open = ""; alAct.pr = ""; }
  }
  alst.render();
}

// A click on a control: the asks its row's confirm wants come first, then the run.
function alActClick(b) {
  if (b.hasAttribute("data-al-keep")) { alAct.ask = ""; alAct.asks = 0; alst.render(); return; }
  if (b.hasAttribute("data-al-open")) {
    alAct.open = b.dataset.alOpen; alAct.pr = b.dataset.pr || ""; alAct.ask = ""; alAct.asks = 0;
    alst.render();
    return;
  }
  const name = b.dataset.act, target = b.dataset.at || "", key = alActKey(name, target);
  // Resolve needs its PR (the table refuses a blank one): say so in place, before any ask.
  if (name === "resolve" && !alAct.pr.trim()) {
    alAct.ask = ""; alAct.asks = 0; alAct.msg[key] = { ok: false, text: "Give the merged fix PR as owner/repo#N." };
    alst.render();
    return;
  }
  const want = ACTION_ASKS[abRow(name)?.confirm] ?? 1, had = alAct.ask === key ? alAct.asks : 0;
  if (had < want) { alAct.ask = key; alAct.asks = had + 1; alst.render(); return; }
  alActGo(name, target);
}

$("alerts").addEventListener("input", (e) => {
  const t = e.target;
  if (t?.hasAttribute?.("data-al-pr")) alAct.pr = t.value;
  else if (t?.dataset?.wf) alHold[t.dataset.wf] = t.value;
});
$("alerts").addEventListener("change", (e) => { const t = e.target; if (t?.dataset?.wf) alHold[t.dataset.wf] = t.value; });
$("alerts").addEventListener("click", (e) => {
  const t = e.target;
  const act = t.closest?.("[data-act], [data-al-keep], [data-al-open]");
  if (act) { if (!act.disabled) alActClick(act); return; }
  const hold = t.closest?.("[data-wk], [data-wkeep], [data-wq]");
  if (hold) { if (!hold.disabled) alHoldClick(hold); return; }
  const rel = t.closest?.("[data-hrel]");
  if (rel) { holdGo(rel, alst.sel); return; }
  if (t.closest("a") || t.closest("details:not(.sec-d)") || t.closest("summary")) return;
  const tr = t.closest("tr.jr");
  if (!tr || !alst.data) return;
  alst.sel = alst.sel === tr.dataset.key ? null : tr.dataset.key;
  alst.render();
});

// The action rows (/api/action) draw its controls, so their answer redraws the tab too.
const alertsTab = tblReads(alst, { ms: ALERTS_REFRESH_MS, kinds: ["alerts", "actions", "queue"], keys: ["/api/action"] });
TABS.alerts = { ...alertsTab, show() { abLoad().then(() => alst.render()); return alertsTab.show(); } };
