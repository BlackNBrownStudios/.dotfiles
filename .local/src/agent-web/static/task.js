"use strict";
// A task's page, `#projects/rows/<id>` (hub_core::links Kind::Row): a board row, or a queue item
// with no row, and its whole life from one read, /api/task/page (hub_core::task_page). Line one
// says what the task is, its state and since when, its ETA and its PR; line two what it needs
// and the row's priority, owner, epic and size (docs/dashboards.md rule 7). Every section and
// fact under them is hub-core's, drawn as a record page's parts (ui.js pagePart). The heavy parts
// read only when the reader opens one (rule 10): a session's transcript and screen, and a PR's
// newest CI run log, each through the route that already serves it. Projects' list inner tab
// shows this page in place of the list while the URL names a row (projects.js renderProjects).

// The row or slug the URL has open, "" on the list.
const taskId = () => pageId("projects", "rows");
const taskPath = () => (taskId() ? "/api/task/page?k=" + encodeURIComponent(taskId()) : null);
// open: the page's folds by key (paint keeps it); heavy: each opened heavy part's read by key,
// { html } once read ({ html, events } for a transcript), { err } when it failed, { wait: true } while it reads.
const tkst = { open: {}, heavy: {}, msg: "", bad: false };
// How many of a session's newest transcript events the page reads; the whole conversation is its session page's.
const TASK_TRANSCRIPT_EVENTS = 60;

// A state word's hue (hub_core tasks Row::state_word, else task_page's item words).
const TASK_STATE_HUE = { doing: "--b-working", running: "--b-working", "on a PR": "--b-working", done: "--b-done", held: "--b-parked", parked: "--b-parked", dropped: "--muted" };
const taskChip = (w) => `<span class="chip" style="--c:var(${TASK_STATE_HUE[w] || "--b-chat"})">${esc(w || NO_DATA)}</span>`;

// The parts of section `title` with label `label`.
const taskParts = (d, title, label) => ((d.sections || []).find((s) => s.title === title)?.parts || []).filter((p) => p.label === label);
const taskLink = (p) => (p.link ? `<a href="${esc(p.link)}"${p.link.startsWith("#") ? "" : ' target="_blank" rel="noopener"'}>${esc(shownFull(p.text))}</a>` : esc(shownFull(p.text)));

// The row's actions on the head, in hub-core `Row::actions` order: each button it gives, as Board
// drew them. A write runs at once with its outcome line; the rest open Board's dialog (board.js
// bFormOpen). Board owns the dialogs and writes; this page supplies the exact row and its outcome line.
const TASK_ACTIONS = {
  start: { label: "Start", write: () => "Queued: it starts when you are away." },
  done: { label: "Done...", form: "done" },
  promote: { label: "Sooner", title: "one release sooner", write: () => "One release sooner." },
  demote: { label: "Later", title: "one release later", write: () => "One release later." },
  move: { label: "Move...", form: "move" },
  edit: { label: "Edit...", form: "edit" },
  prio: { label: "Priority...", form: "priority" },
  tag: { label: "Tags...", form: "tag" },
  lane: { label: "To AI lane", title: "onto the agent board, not started", write: (r) => `${r.id} is on the AI lane, not started.`, id: true },
  drop: { label: "Drop...", form: "drop" },
  reopen: { label: "Reopen...", form: "reopen" },
};
function taskActions(d) {
  if (!d.row) return "";
  return (d.actions || []).filter((a) => TASK_ACTIONS[a]).map((a) => {
    const t = TASK_ACTIONS[a];
    return `<button type="button" class="btn sm" data-task-action="${a}"${t.title ? ` title="${esc(t.title)}"` : ""}${pendingAttrs(bPend(a, d.row))}>${esc(t.label)}</button>`;
  }).join("");
}

// A move goes to a project the board feed lists (/api/board's `projects`, the read Board's own
// dialogs used), read for the row's project; a read that fails is said on the line. It reads past
// the query cache (apiRead): that holds one /api/board answer, Board's view, which this read must
// not replace.
async function taskMove(id, r, say) {
  let feed;
  try { feed = await apiRead("/api/board?" + new URLSearchParams({ scope: r.profile + "/" + r.project })); } catch (e) { say(`Projects to move to ${NOT_READ}: ${e.message}`, true); return; }
  if (taskId() === id) bFormOpen("move", r, say, feed?.projects || []);
}

function taskSay(id, msg, bad = false) {
  if (taskId() !== id) return;
  tkst.msg = msg; tkst.bad = bad;
  taskRender();
}

// Line one and line two, under the breadcrumb back to the list.
function taskHead(d) {
  const pr = taskParts(d, "PRs, CI", "PR").find((p) => p.link);
  const one = [`<b>${esc(d.id)}</b>`, taskChip(d.state)];
  if (d.since) one.push(`<span class="muted">since</span> ${esc(d.since)}`);
  if (d.eta) one.push(`<span class="muted">lands</span> ${esc(shownFull(d.eta))}`);
  if (pr) one.push(taskLink(pr));
  const two = [`needs: ${esc(shownFull(d.needs) || "nothing")}`];
  for (const label of ["Priority", "Owner", "Epic", "Size"]) {
    const p = taskParts(d, "Row", label)[0];
    if (p) two.push(`${esc(label.toLowerCase())} ${taskLink(p)}`);
  }
  return pageHead("", shownFull(d.title), null, taskActions(d)) + `<div class="cline">${one.join(" ")}</div><div class="cline">${two.join(" | ")}</div>`;
}

// A heavy part's fold: shut until opened, then what its read gave.
function taskHeavy(k, summary) {
  const h = tkst.heavy[k];
  const body = !h ? "" : h.wait ? `<div class="muted">Reading...</div>` : h.err ? errPanel(h.err) : h.html;
  return cfold(k, summary, `<div class="tkheavy">${body}</div>`, tkst.open);
}

// One part, with its heavy folds: a session's transcript and screen, a PR's newest CI run log.
function taskPart(p) {
  const row = pagePart(p), ref = shownFull(p.text);
  if (p.label === "Session") return row + taskHeavy("tx:" + ref, "Transcript") + taskHeavy("sc:" + ref, "Screen");
  if (p.label === "CI" && p.link) return row + taskHeavy("ci:" + p.link, "Newest run's log");
  return row;
}

function taskSection(s) {
  return secHead("", s.title, null, s.parts.some((p) => p.warn) ? "warn" : "", "h3") + `<div class="panel">${s.parts.map(taskPart).join("")}</div>`;
}

function taskHtml(d) {
  return taskHead(d) + (tkst.msg ? (tkst.bad ? errPanel(tkst.msg, { id: "t-msg" }) : `<div class="cline muted" role="status">${esc(tkst.msg)}</div>`) : "") + errPanels(d.errors) + (d.sections || []).map(taskSection).join("");
}

// The heavy reads, by a fold key's kind: each answers { html } for the fold or throws its why.
const TASK_HEAVY = {
  // The newest events of the session's conversation, drawn as its session page draws them.
  async tx(sid) {
    const page = await query(`/api/transcript?t=${encodeURIComponent(sid)}&limit=${TASK_TRANSCRIPT_EVENTS}`, { stale: 0 });
    const more = page.start > 0 ? `<div class="muted">The newest ${page.events.length} events; <a href="${esc(hrefTo("session", sid))}">the whole conversation</a>.</div>` : "";
    // The events stay with the fold: a session page read since clears convo.js's step maps.
    const events = page.events || [];
    return { html: more + `<div class="tkconvo">${convoHtml(events)}</div>`, events };
  },
  // The pane of a session still on one (the sidebar's sessions); an ended one has none.
  async sc(sid) {
    const a = (st.agents || []).find((x) => x.session === sid);
    if (!a) return { html: `<div class="muted">No pane: the session ended or runs where this page cannot reach.</div>` };
    const text = await query(`/api/screen?t=${encodeURIComponent(a.target)}`, { stale: 0 });
    return { html: `<pre class="joblog">${esc(String(text || "").replace(/\s+$/, ""))}</pre>` };
  },
  // The PR's newest CI run (its link is Infra's runs searched to the PR) and that run's log.
  async ci(link) {
    const at = link.indexOf("?");
    const runs = await query("/api/builds" + (at < 0 ? "" : link.slice(at)), { stale: 0 });
    const r = runs?.rows?.[0];
    if (!r) return { html: `<div class="muted">No CI run of this PR in the ledger's 30 days.</div>` };
    const q = new URLSearchParams({ forge: r.forge, repo: r.repo, run_id: r.id, attempt: r.attempt });
    const text = await query("/api/builds/log?" + q, { stale: 0 });
    return { html: `<div class="cline">${esc(shownFull(r.title) || r.workflow || "")} <span class="muted">${esc(r.state || "")}</span></div><pre class="joblog">${esc(text || "(empty)")}</pre>` };
  },
};

// A heavy fold opened: read it once while it stays open. The redraw that shows the answer fires
// `toggle` on the open fold again, so an answer, read or failed, stays until the reader shuts the
// fold (the toggle listener drops it), and the next open reads fresh. A read lands only while its
// own wait is still in the slot: not after the fold was shut, nor after the page left the task.
async function taskOpen(k) {
  const heavy = tkst.heavy;
  if (heavy[k]) return;
  const at = k.indexOf(":"), kind = k.slice(0, at), ref = k.slice(at + 1);
  if (!TASK_HEAVY[kind]) return;
  const wait = { wait: true };
  heavy[k] = wait;
  taskRender();
  let got;
  try { got = await TASK_HEAVY[kind](ref); } catch (e) { got = { err: e.message }; }
  if (heavy !== tkst.heavy || heavy[k] !== wait) return;
  heavy[k] = got;
  taskRender();
}

// The page left: its folds and reads go, so coming back to the same task reads them fresh.
function taskLeave() {
  Object.assign(tkst, { open: {}, heavy: {}, msg: "", bad: false });
  taskShown = "";
}

// The page, kept or read; a failed re-read keeps the last page under why. Another task's page
// drops what the last one opened.
let taskShown = "";
function taskRender() {
  const id = taskId(), el = $("p-task");
  if (!id || st.tab !== "projects") return;
  if (id !== taskShown) {
    Object.assign(tkst, { open: {}, heavy: {}, msg: "", bad: false });
    taskShown = id;
  }
  const path = taskPath(), p = queryPeek(path);
  const mine = p && p.path === path && p.data !== undefined, err = p && p.errPath === path ? p.err : null;
  const crumb = `<nav class="crumb" aria-label="breadcrumb"><a href="${withQuery(hrefTo("tab", "projects"), st.views.projects)}">Projects</a> <span class="muted">&gt;</span> <b>${esc(id)}</b></nav>`;
  paint(el, crumb + (mine ? stalePanel(err) + taskHtml(p.data) : readPanel(err, "Reading the task...")), tkst.open);
}

// Read while the list inner tab shows a task's page; a queue or outbox change reads it again.
const taskQ = queryTab("projects", {
  shown: () => st.tab === "projects" && !!taskId(),
  reads: () => [taskPath()],
  keys: ["/api/task/page"],
  draw: taskRender,
  kinds: { queue: ["/api/task/page"], outbox: ["/api/task/page"] },
});

$("p-task").addEventListener("toggle", (e) => {
  const d = e.target, k = d.dataset?.k;
  if (!k || !d.matches?.("details")) return;
  if (d.open) taskOpen(k);
  else delete tkst.heavy[k];
}, true);
$("p-task").addEventListener("click", (e) => {
  const button = e.target.closest?.("[data-task-action]");
  if (button) {
    const id = taskId(), d = queryPeek(taskPath())?.data, verb = button.dataset.taskAction;
    if (!d?.row || !(d.actions || []).includes(verb)) return;
    const say = (msg, bad) => taskSay(id, msg, bad), t = TASK_ACTIONS[verb];
    if (!t) return;
    if (t.write) bRowWrite(button, t.id ? { verb, id: d.row.id } : { verb }, d.row, t.write(d.row), say);
    else if (t.form === "move") taskMove(id, d.row, say);
    else bFormOpen(t.form, d.row, say);
    return;
  }
  const step = e.target.closest?.("[data-step]");
  if (!step) return;
  const events = tkst.heavy[step.closest("details")?.dataset?.k]?.events;
  if (events) convoKeep(events);
  convoStep(step);
});
