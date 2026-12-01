"use strict";
// The Intake panel under Daily's outbox box: one row per line waiting in the outbox and in each
// project's `## Inbox`, with the answer a triage dry run kept for it (hub_core::intake_review,
// served by GET /api/outbox/review). Every button is a row of the action table, so the page writes
// nothing itself: Propose is `intake-propose` (the dry run that keeps answers), File as, Dup of and
// Skip change a kept answer (`intake-change`), Apply files the approved ones (`intake-apply`), and
// Move and Drop route an outbox line (`outbox-move`, `outbox-drop`, `notes outbox move|drop`).
// A line with no kept answer changes only after Propose keeps one; a line of a project switched
// `#inbox/off` shows with no actions, since no dry run or apply reads it.

const tri = { data: null, err: null, approved: new Set(), busy: "", said: null, built: false };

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

const triSource = (l) => (l.from === "outbox" ? `<span class="muted">outbox</span>` : `<a class="wl" href="${hrefTo("project", l.from)}">${esc(l.from)}</a>`);

function triLine(l, i) {
  const says = l.off ? `inbox off: no sweep reads ${l.from}` : l.says || "no kept answer yet: Propose keeps one";
  const can = !l.off && !tri.busy;
  const kept = can && l.hash;
  const dis = (on) => (on ? "" : " disabled");
  const box = `<input type="checkbox" data-t="approve" data-i="${i}" aria-label="approve"${tri.approved.has(l.hash) ? " checked" : ""}${dis(kept)}>`;
  const acts = [
    `<button type="button" class="btn sm" data-t="file" data-i="${i}"${dis(kept)}>File as...</button>`,
    `<button type="button" class="btn sm" data-t="dup" data-i="${i}"${dis(kept)}>Dup of...</button>`,
    `<button type="button" class="btn sm" data-t="skip" data-i="${i}"${dis(kept)}>Skip: why</button>`,
  ];
  // `notes outbox move|drop` take outbox lines; a project's inbox line moves on its board.
  if (l.from === "outbox") {
    const opts = (tri.data.projects || []).map((p) => `<option value="${esc(p)}">${esc(p)}</option>`).join("");
    acts.push(`<select class="sm" data-t="move" data-i="${i}" aria-label="move to"${dis(can)}><option value="">Move to...</option>${opts}</select>`);
    acts.push(`<button type="button" class="btn sm" data-t="drop" data-i="${i}"${dis(can)}>Drop</button>`);
  }
  return { cells: [box, rec2(esc(l.text), l.raw, esc(says), says), triSource(l), acts.join(" ")], cls: l.off ? "muted" : "" };
}

function triHead(d) {
  const runner = d && d.runner_on != null ? (d.runner_on ? "on" : "off") : "unknown";
  const off = [...new Set((d?.lines || []).filter((l) => l.off).map((l) => l.from))];
  const n = tri.approved.size;
  const btn = (t, label, on) => `<button type="button" class="btn" data-t="${t}"${on && !tri.busy ? "" : " disabled"}>${esc(label)}</button>`;
  return `<div class="cline"><span class="muted">runner <a class="wl" href="${hrefTo("runner", "inbox-triage")}">inbox-triage</a>: ${runner}` +
    `${off.length ? `; inbox off: ${esc(off.join(", "))}` : ""}; switches in <a class="wl" href="${hrefTo("tab", "settings")}">Settings</a></span> ` +
    `${btn("propose", "Propose", true)} ${btn("apply", `Apply ${n} approved`, n > 0)}</div>`;
}

function triRender() {
  const el = $("o-intake");
  if (!el) return;
  const d = tri.data;
  const lines = d?.lines || [];
  const errs = [tri.err, ...(d?.errors || []).map((e) => `unread: ${e}`)].filter(Boolean).map((e) => errPanel(e)).join("");
  const said = tri.said ? (tri.said.ok ? `<div class="cline muted">${esc(tri.said.text)}</div>` : errPanel(tri.said.text)) : "";
  const body = !d ? `<div class="muted">Reading the waiting lines...</div>`
    : lines.length ? tblRec(lines.map(triLine), "o-intake") : `<div class="empty">Nothing waits in the outbox or a project's inbox.</div>`;
  el.innerHTML = secHead("intake", "Intake", d ? lines.length : null) + triHead(d) + errs + said + body;
}

// One action-table row: `ask` is the page's question for a row whose confirm asks, `params` carry
// `confirm` already when the page's own prompt was the ask. Then reads the review again and says
// what the CLI printed or why it refused.
async function triRun(name, params, ask) {
  tri.busy = name; tri.said = null;
  triRender();
  try {
    await actionTable();
    const r = await actRun(name, params, ACTION_ASKS[actionDef(name)?.confirm] > 0 && !params.confirm ? ask : null);
    if (r) tri.said = { ok: true, text: String(r.output || "").trim().split("\n").pop() || `${actionDef(name)?.label || name}: done.` };
  } catch (e) { tri.said = { ok: false, text: e.message }; }
  tri.busy = "";
  await triRead();
}

// What each row button asks and runs, [row, params]; a prompt said no to runs nothing (null).
const TRI_ACTS = {
  file(l) {
    const rows = prompt("File as: the row's words with its tags (empty files the line as it reads).", l.text);
    if (rows == null) return null;
    return ["intake-change", rows.trim() ? { target: l.hash, action: "file", rows: rows.trim() } : { target: l.hash, action: "file" }];
  },
  dup(l) {
    const id = (prompt("Duplicate of which row id?") || "").trim();
    return id ? ["intake-change", { target: l.hash, action: "dup", id }] : null;
  },
  skip(l) {
    const why = (prompt("Skip it: why?") || "").trim();
    return why ? ["intake-change", { target: l.hash, action: "skip", why }] : null;
  },
  drop(l) {
    // The prompt is the drop's one ask: OK with no words drops it with no why.
    const why = prompt(`Drop "${l.text}" from the outbox? Why (optional):`, "");
    if (why == null) return null;
    return ["outbox-drop", why.trim() ? { target: l.raw, why: why.trim(), confirm: true } : { target: l.raw, confirm: true }];
  },
};

function triClick(e) {
  const b = e.target.closest("[data-t]");
  if (!b || b.disabled || tri.busy || b.tagName === "SELECT") return;
  const t = b.dataset.t, l = tri.data?.lines[Number(b.dataset.i)];
  if (t === "approve") {
    if (l?.hash) b.checked ? tri.approved.add(l.hash) : tri.approved.delete(l.hash);
    triRender();
    return;
  }
  if (t === "propose") return triRun("intake-propose", {}, "Propose: run a triage dry run over every waiting line and keep its answers?");
  if (t === "apply") {
    const only = [...tri.approved];
    return triRun("intake-apply", { only: only.join(",") }, `File the ${only.length} approved line${only.length === 1 ? "" : "s"} as their kept answers say?`);
  }
  const run = l && TRI_ACTS[t] && TRI_ACTS[t](l);
  if (run) triRun(run[0], run[1]);
}

function triChange(e) {
  const s = e.target.closest("select[data-t='move']");
  if (!s || !s.value || tri.busy) return;
  const l = tri.data?.lines[Number(s.dataset.i)], to = s.value;
  s.value = "";
  if (l) triRun("outbox-move", { target: l.raw, project: to }, `Move "${l.text}" to ${to}'s inbox?`);
}

// outbox.js draws the box once and calls these: show on every open, onEvent on its pushed kinds.
const TRIAGE = {
  show() {
    if (!tri.built) {
      tri.built = true;
      $("o-intake").addEventListener("click", triClick);
      $("o-intake").addEventListener("change", triChange);
    }
    actionTable().catch(() => {});
    triRender();
    triRead();
  },
  onEvent() { triRead(); },
};
