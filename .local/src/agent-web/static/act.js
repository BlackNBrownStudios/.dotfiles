"use strict";
// The action table's buttons on any record (hub_core::action_table, served by GET /api/action).
// A record's owner registers its bar once (`actBar(key, redraw, done)`) and draws buttons with
// `actBtn(key, name, params)`; a row whose confirm is "no" posts on the click, a "once" row arms
// its prompt in place and a "twice" row asks again before it posts to POST /api/action/{name}.
// What the action printed, or why it was refused, shows under the bar (`actSaid`), and `done`
// re-reads the record. The words, the confirm and the danger are the table's: one place names
// each action, and this page adds no write path of its own.

const actT = { err: null, arm: null, busy: null, said: {}, bars: {} };
// The table is ui.js's (`actionTable`, read once a session), asked for at load and again by a
// record's own read after a read failed (from a read, never a draw: a draw that read would loop on
// a server that keeps failing). Each bar draws again once it lands.
const actLoad = () => actionTable().then(() => { actT.err = null; }, (e) => { actT.err = e.message; })
  .then(() => Object.values(actT.bars).forEach((b) => b.redraw()));
actLoad();
// Whether the table has been read.
const actRead = () => !!actionRows?.length;
// What a bar draws while the table is unread: why, once a read failed.
const actUnread = () => (actT.err ? errPanel(`Actions unread: ${actT.err}`, { cls: "msg" }) : "");
// A bar now on another record: its prompt and its last answer were the old record's.
function actForget(bar) {
  delete actT.said[bar];
  if (actT.arm?.key.startsWith(bar + "|")) actT.arm = null;
}

const actRow = actionDef;
// The open prompt, when it is this button's.
const actArmed = (key) => (actT.arm?.key === key ? actT.arm : null);

// Register a record's bar: `redraw` paints it again (arming, busy, the answer), `done` re-reads
// the record after an action ran.
function actBar(key, redraw, done) { actT.bars[key] = { redraw, done }; }

const actKey = (bar, name, params) => `${bar}|${name}|${JSON.stringify(params)}`;

// One action's button for the record `params` names. `o.ask` names a param the human types (an
// input before the button), `o.text` words the button instead of the row's label. Nothing until
// the table is read, and nothing for a row the server does not have.
function actBtn(bar, name, params = {}, o = {}) {
  const r = actRow(name);
  if (!r) return "";
  const key = actKey(bar, name, params), arm = actArmed(key);
  const data = `data-tact-bar="${esc(bar)}" data-tact="${esc(name)}" data-tact-params="${esc(JSON.stringify(params))}"`;
  const danger = r.danger ? " danger" : "";
  if (actT.busy === key) return `<button class="btn sm" disabled><span class="spin"></span>${esc(r.label)}...</button>`;
  if (arm) {
    const asked = Object.entries(arm.typed).map(([k, v]) => `${k} "${v}"`).join(", ");
    const q = arm.step === 2 ? `Sure? ${r.label} ${r.describe}.` : `${r.label}${asked ? ` (${asked})` : ""}? This will ${r.describe}.`;
    return `<span class="capask"><span class="q">${esc(q)}</span>` +
      `<button class="btn sm primary${danger}" ${data} data-tact-go>Yes, ${esc(r.label.toLowerCase())}</button>` +
      `<button class="btn sm" ${data} data-tact-no>Cancel</button></span>`;
  }
  const input = o.ask ? `<input class="tactin" data-tact-in="${esc(o.ask)}" placeholder="${esc(o.ask)}" size="10">` : "";
  return `<span class="tactgrp">${input}<button class="btn sm${danger}" ${data} title="${esc(r.describe)}"${actT.busy ? " disabled" : ""}>${esc(o.text || r.label)}</button></span>`;
}

// The last answer on a bar: what the action printed, or why it failed.
function actSaid(bar) {
  const s = actT.said[bar];
  return !s ? "" : s.err ? errPanel(s.msg, { cls: "msg" }) : `<div class="msg">${esc(s.msg)}</div>`;
}

// Run a row from its bar: the bar asked already, so ui.js's actRun posts with no prompt of its own.
async function actGo(bar, name, params) {
  const r = actRow(name), key = actKey(bar, name, params), b = actT.bars[bar];
  actT.arm = null;
  actT.busy = key;
  b?.redraw();
  try {
    const out = await actRun(name, { ...params, confirm: r.confirm !== "no" });
    actT.said[bar] = { msg: `${r.label}: done${out && out.output ? "\n" + out.output : ""}`, err: false };
  } catch (e) {
    actT.said[bar] = { msg: `${r.label} failed. ${e.message}`, err: true };
  }
  actT.busy = null;
  b?.redraw();
  b?.done();
}

// One handler for every bar: a click arms, asks again, cancels or runs.
function actClick(e) {
  const btn = e.target.closest("[data-tact]");
  if (!btn) return;
  e.stopPropagation();
  const bar = btn.dataset.tactBar, name = btn.dataset.tact, r = actRow(name);
  if (!r || actT.busy) return;
  const params = JSON.parse(btn.dataset.tactParams || "{}"), key = actKey(bar, name, params), b = actT.bars[bar];
  if (btn.dataset.tactNo !== undefined) { actT.arm = null; b?.redraw(); return; }
  if (btn.dataset.tactGo !== undefined) {
    const arm = actArmed(key);
    if (!arm) return;
    if (r.confirm === "twice" && arm.step === 1) { arm.step = 2; b?.redraw(); return; }
    actGo(bar, name, { ...params, ...arm.typed });
    return;
  }
  // The typed params are taken now: arming redraws the bar, and the input with it.
  const typed = {};
  btn.parentElement?.querySelectorAll?.("[data-tact-in]").forEach((i) => { if (i.value.trim()) typed[i.dataset.tactIn] = i.value.trim(); });
  const missing = (r.params || []).find((p) => p.required && !(p.name in params) && !(p.name in typed));
  delete actT.said[bar];
  if (missing) { actT.said[bar] = { msg: `${r.label} needs a ${missing.name}.`, err: true }; b?.redraw(); return; }
  if (r.confirm === "no") { actGo(bar, name, { ...params, ...typed }); return; }
  actT.arm = { key, step: 1, typed };
  b?.redraw();
}
document.addEventListener("click", actClick, true);
