"use strict";
// The inbox's panel on Flow (`#flow/inbox`, queue.js draws it under the rail when the inbox is
// picked): one row per line waiting in the outbox and in each project's `## Inbox`, the lines the
// rail counts (notes-cli `board --json` `inbox`), with who put it there, how long it has waited,
// why it is held and the answer a triage dry run kept for it (hub_core::intake_review, served by
// GET /api/outbox/review). Every button is a row of the action table, so the page writes nothing
// itself: Propose is `intake-propose` (the dry run that keeps answers), File as, Dup of and Skip
// change a kept answer (`intake-change`), To sheet sets it to file the line on the human's sheet
// (`intake-change` with lane human, QUEUE.md's `to-sheet` exit), Apply files the approved ones
// (`intake-apply`), Move routes an outbox line (`outbox-move`, `notes outbox move`), and Drop takes
// any line out filing nothing: an outbox line by `outbox-drop` (`notes outbox drop`), a project's
// line by `inbox-drop` (`notes ptask <p> --exact file --skip`, from its sheet's lane). Each project with lines or switched off carries its `#inbox/off`
// switch, posted to /api/settings/project, the writer Settings uses. A line with no kept answer
// changes only after Propose keeps one; a line no dry run or apply reads (its project switched off,
// or on an agent sheet) shows with Drop alone and says why.

// The quiet wait before a pushed event re-reads the review: a UI debounce, not a poll. The outbox
// autosaves every 1.5s while typing and each save is an event, and one read runs every reader.
const TRI_EVENT_IDLE_MS = 5000;
// The column names over the rows; each row's cells follow this order (triLine).
const TRI_COLS = ["", "line / kept answer", "project", "source", "age", "why held", ""];

const tri = { data: null, err: null, approved: new Set(), busy: "", said: null, built: false, timer: null };

// The approvals the page holds: only lines still waiting with a kept answer stay approved.
function triKeep() {
  const live = new Set((tri.data?.lines || []).filter((l) => l.hash && !l.off).map((l) => l.hash));
  for (const h of [...tri.approved]) if (!live.has(h)) tri.approved.delete(h);
}

const triRead = coalesce(async () => {
  try { tri.data = await api("/api/outbox/review"); tri.err = null; } catch (e) { tri.err = e.message; }
  triKeep();
  triRender();
});

// An outbox line has no sheet lane; a project's line names the sheet it waits on (hub_core
// intake_review `lane`), so a project that happens to be named `outbox` is still a project.
const triOutbox = (l) => l.lane == null;
const triFrom = (l) => (triOutbox(l) ? `<span class="muted">outbox</span>` : `<a class="wl" href="${hrefTo("project", l.from)}">${esc(l.from)}</a>`);

function triLine(l, i, opts) {
  const says = l.off ? `${l.held || "inbox off"}: no sweep reads it` : l.says || "no kept answer yet: Propose keeps one";
  const can = !l.off && !tri.busy;
  const kept = can && l.hash;
  const dis = (on) => (on ? "" : " disabled");
  const box = `<input type="checkbox" data-t="approve" data-i="${i}" aria-label="approve"${tri.approved.has(l.hash) ? " checked" : ""}${dis(kept)}>`;
  const acts = [
    `<button type="button" class="btn sm" data-t="file" data-i="${i}"${dis(kept)}>File as...</button>`,
    `<button type="button" class="btn sm" data-t="dup" data-i="${i}"${dis(kept)}>Dup of...</button>`,
    `<button type="button" class="btn sm" data-t="skip" data-i="${i}"${dis(kept)}>Skip: why</button>`,
    `<button type="button" class="btn sm" data-t="sheet" data-i="${i}"${dis(kept)}>To sheet</button>`,
  ];
  // `notes outbox move` takes outbox lines; a project's inbox line moves on its board. Drop needs no
  // sweep, so it works on every line, one switched off or on an agent sheet too.
  if (triOutbox(l)) {
    acts.push(`<select class="sm" data-t="move" data-i="${i}" aria-label="move to"${dis(can)}><option value="">Move to...</option>${opts}</select>`);
  }
  acts.push(`<button type="button" class="btn sm" data-t="drop" data-i="${i}"${dis(!tri.busy)}>Drop</button>`);
  const age = l.since != null ? ago(l.since) : "-";
  const held = l.held ? `<span class="warn">${esc(l.held)}</span>` : "";
  return { cells: [box, rec2(esc(l.text), l.raw, esc(says), says), triFrom(l), esc(l.source || ""), age, held, acts.join(" ")], cls: l.off ? "muted" : "" };
}

// A project's `#inbox/off` switch: its state, a click flips it.
function triSwitch(b) {
  const key = `${b.profile}/${b.project}`, to = b.off ? "on" : "off";
  return `<button type="button" class="btn sm" data-t="inbox" data-p="${esc(key)}" data-v="${to}" title="${esc(b.project)} inbox ${b.off ? "off" : "on"}: click for ${to}"${tri.busy ? " disabled" : ""}>` +
    `${esc(b.project)} ${b.off ? `<span class="warn">off</span>` : "on"}</button>`;
}

function triHead(d) {
  const runner = d && d.runner_on != null ? (d.runner_on ? "on" : "off") : NOT_READ;
  const n = tri.approved.size;
  const btn = (t, label, on) => `<button type="button" class="btn" data-t="${t}"${on && !tri.busy ? "" : " disabled"}>${esc(label)}</button>`;
  const sw = (d?.inboxes || []).map(triSwitch).join(" ");
  return `<div class="cline"><span class="muted">runner <a class="wl" href="${hrefTo("runner", "inbox-triage")}">inbox-triage</a>: ${runner}</span> ` +
    `${btn("propose", "Propose", true)} ${btn("apply", `Apply ${n} approved`, n > 0)}</div>` +
    (sw ? `<div class="cline"><span class="muted">#inbox/off:</span> ${sw} <span class="muted">every project in <a class="wl" href="${hrefTo("section", "settings/intake")}">Settings</a></span></div>` : "");
}

// The panel's html: queue.js puts it under the rail, and triRender repaints it in place.
function triHtml() {
  const d = tri.data;
  const lines = d?.lines || [];
  const opts = (d?.projects || []).map((p) => `<option value="${esc(p)}">${esc(p)}</option>`).join("");
  const errs = [tri.err, ...(d?.errors || []).map((e) => `${NOT_READ}: ${e}`)].filter(Boolean).map((e) => errPanel(e)).join("");
  const said = tri.said ? (tri.said.ok ? `<div class="cline muted">${esc(tri.said.text)}</div>` : errPanel(tri.said.text)) : "";
  const body = !d ? `<div class="muted">Reading the waiting lines...</div>`
    : lines.length ? `<div class="panel kb-scroll">${tblRec(lines.map((l, i) => triLine(l, i, opts)), "q-inbox", TRI_COLS)}</div>` : `<div class="empty">Nothing waits in the outbox or a project's inbox.</div>`;
  return triHead(d) + errs + said + body;
}

function triRender() {
  const el = $("q-inbox");
  if (el) el.innerHTML = triHtml();
}

// One action-table row, after `ask` when the row asks first (actRun); then reads the review again
// and says what the CLI printed or why it refused.
async function triRun(name, params, ask) {
  tri.busy = name; tri.said = null;
  triRender();
  try {
    const r = await actRun(name, params, ask);
    if (r) tri.said = { ok: true, text: String(r.output || "").trim().split("\n").pop() || `${name}: done.` };
  } catch (e) { tri.said = { ok: false, text: e.message }; }
  tri.busy = "";
  await triRead();
}

// A project's inbox switched through Settings' writer, `notes projects` under it; then a read.
async function triSet(key, value) {
  const [profile, name] = key.split("/");
  tri.busy = "inbox"; tri.said = null;
  triRender();
  try {
    await post("/api/settings/project", { profile, name, field: "inbox", value });
    tri.said = { ok: true, text: `${name} inbox ${value}.` };
  } catch (e) { tri.said = { ok: false, text: `${name} inbox: ${e.message}` }; }
  tri.busy = "";
  await triRead();
}

// What each row button asks and runs, [row, params, ask]; a prompt said no to runs nothing (null).
// An empty value is an absent param (action_table), so an optional field is sent as typed.
const TRI_ACTS = {
  file(l) {
    const rows = prompt("File as: the row's words with its tags (empty files the line as it reads).", l.text);
    if (rows == null) return null;
    return ["intake-change", { target: l.hash, action: "file", rows: rows.trim() }];
  },
  dup(l) {
    const id = (prompt("Duplicate of which row id?") || "").trim();
    return id ? ["intake-change", { target: l.hash, action: "dup", id }] : null;
  },
  skip(l) {
    const why = (prompt("Skip it: why?") || "").trim();
    return why ? ["intake-change", { target: l.hash, action: "skip", why }] : null;
  },
  // Filed as it reads on the human's sheet once applied; a changed answer asks nothing.
  sheet: (l) => ["intake-change", { target: l.hash, action: "file", lane: "human" }],
  drop(l) {
    // The prompt is the drop's one ask: OK with no words drops it with no why.
    const where = triOutbox(l) ? "the outbox" : `${l.from}'s inbox`;
    const why = prompt(`Drop "${l.text}" from ${where}? Why (optional):`, "");
    if (why == null) return null;
    if (triOutbox(l)) return ["outbox-drop", { target: l.raw, why: why.trim(), confirm: true }];
    return ["inbox-drop", { target: l.raw, project: l.from, lane: l.lane || "", why: why.trim(), confirm: true }];
  },
};

// The listeners sit on the Flow tab, since a redraw of its table replaces the panel.
function triClick(e) {
  const b = e.target.closest("#q-inbox [data-t]");
  if (!b || b.disabled || tri.busy || b.tagName === "SELECT") return;
  const t = b.dataset.t, l = tri.data?.lines[Number(b.dataset.i)];
  if (t === "approve") {
    if (l?.hash) b.checked ? tri.approved.add(l.hash) : tri.approved.delete(l.hash);
    triRender();
    return;
  }
  if (t === "inbox") return triSet(b.dataset.p, b.dataset.v);
  if (t === "propose") return triRun("intake-propose", {}, "Propose: run a triage dry run over every waiting line and keep its answers?");
  if (t === "apply") {
    const only = [...tri.approved];
    return triRun("intake-apply", { only: only.join(",") }, `File the ${only.length} approved line${only.length === 1 ? "" : "s"} as their kept answers say?`);
  }
  const run = l && TRI_ACTS[t] && TRI_ACTS[t](l);
  if (run) triRun(...run);
}

function triChange(e) {
  const s = e.target.closest("#q-inbox select[data-t='move']");
  if (!s || !s.value || tri.busy) return;
  const l = tri.data?.lines[Number(s.dataset.i)], to = s.value;
  s.value = "";
  if (l) triRun("outbox-move", { target: l.raw, project: to }, `Move "${l.text}" to ${to}'s inbox?`);
}

// queue.js calls these: html under the rail, show when the inbox is picked (a read now), onEvent
// on the kinds that move a waiting line or a switch (a read once they go quiet).
const TRIAGE = {
  html: () => `<div id="q-inbox">${triHtml()}</div>`,
  show() {
    if (!tri.built) {
      tri.built = true;
      $("flow").addEventListener("click", triClick);
      $("flow").addEventListener("change", triChange);
    }
    triRead();
  },
  onEvent(ev) {
    if (ev.kind !== "outbox" && ev.kind !== "settings" && ev.kind !== "resync") return;
    clearTimeout(tri.timer); tri.timer = setTimeout(triRead, TRI_EVENT_IDLE_MS);
  },
};
