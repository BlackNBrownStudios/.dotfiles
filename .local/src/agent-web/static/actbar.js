"use strict";
// The action bar: buttons for rows of hub-core's action table (GET /api/action), drawn on the
// record they act on. A button arms its confirm here in the page (a dangerous row asks twice), the
// confirm's own button posts /api/action/{name} with the record's params and any the reader typed,
// and the bar says what the command printed or why it was refused. The table owns every row's
// words, params and command, so a page names rows and passes the record's params, nothing else.
//
// actBar(key, names, fixed, after, opts) is the bar's HTML: key names this bar on its page
// (`runner:inbox-triage`), names its rows, fixed the params the record supplies ({target}), after
// what re-reads the record once a run ends. opts.ask is the confirm's words in place of the row's
// own; opts.label a button's in place of its row's, for every row, or by row name ({ "item-cancel":
// "Stop and cancel" }); opts.on keeps only the rows on that record (a page that names a state's
// rows before they are read); opts.pick a param's choices, drawn as a select in place of its input
// (a move's accounts); opts.draw the page's own redraw of the part holding the bar, run in place of
// redrawing the bar alone (a part drawn differently while armed); opts.draft the params a row starts
// armed with, typed already; opts.invalidates the reads its run drops (mutate's); opts.until what a
// run waits for before its control is freed (mutate's after: the re-read that takes the row away);
// opts.pending the write's id in place of the bar's own, for a page control that spins with it;
// opts.lock a group of ids one write at a time runs in; opts.danger a row this record makes
// dangerous; opts.done(answer) tells a run that worked in the page's own words, and opts.fail(words)
// a refusal it answers itself (true), in place of the bar's. A row's other params are inputs
// while it is armed, and its Yes stays disabled until every required one is typed. The bar keeps
// its state by key (a stable id of the record, never its changing text), so a page that redraws it
// mid-confirm keeps the confirm, and a refused run keeps it too, with what was typed.
//
// A page's own control (a rail switch, a row's form) asks here too: its click calls
// actAsk(key, name, fixed, after, opts), which arms the row, and actSlot(key) in the page's HTML is
// where the question, the run and its refusal show. A control whose own click is the confirm (a
// segmented pick, a toast's Undo) posts through actSend. No other file confirms an action
// (tests/agent-web/text.test.mjs).

const AB = { rows: null, err: null, read: null, bars: {}, armed: {}, vals: {}, msg: {} };
// A bar's pending id: the write its Yes runs (mutate's o.pending), busy until it settles, as it is
// while any write of its opts.lock runs.
const abPend = (key) => AB.bars[key]?.opts.pending || `ab:${key}`;
const abBusy = (key) => { const lock = AB.bars[key]?.opts.lock; return mutating(abPend(key)) || !!(lock && mutating(lock)); };
// The rows, read once a page through query.js, here and nowhere else: every page that names a row
// (a bar, Daily's capture bar, Alerts' buttons) asks abLoad and abRow, so no second copy can
// disagree. The browser keeps them, so a page opened again draws its bars at once from the last
// rows while the page's one read replaces them. A failed read with no rows held (a restart, a 401
// before sign-in) says so on every bar with a Retry (abErr), and is read again by the next bar
// drawn, so bars come back with the page's next refresh. The promise never throws: it gives the
// rows, or null with the reason in AB.err. The bars redraw off a branch of it, so a throw in a
// redraw is its own error in the console, never this promise's.
const AB_PATH = "/api/action";
function abRead() {
  AB.read = query(AB_PATH, { stale: 0, keep: true }).then((r) => {
    if (!Array.isArray(r)) throw new Error("the answer is not a list of rows");
    AB.rows = r; AB.err = null;
  }).catch((e) => { AB.err = e.message; })
    .then(() => { AB.read = null; return AB.rows; });
  AB.read.then(abRedrawAll);
  return AB.read;
}
// The read out, else the rows held, else a read.
const abLoad = () => AB.read || (AB.rows ? Promise.resolve(AB.rows) : abRead());
{ const k = queryPeek(AB_PATH); if (k && Array.isArray(k.data)) AB.rows = k.data; }
abRead();

const abRow = (n) => (AB.rows || []).find((r) => r.name === n);
// The failed read of the rows, for a page that draws them outside a bar: over rows kept from an
// earlier visit it says they were not read again; nothing once a read lands.
const abErr = () => (!AB.err ? "" : errPanel(AB.rows ? `Actions kept, not read again: ${AB.err}` : `Actions not read: ${AB.err}`, { cls: "msg" }));
const abLabel = (b, r) => { const l = b.opts.label; return (l && typeof l === "object" ? l[r.name] : l) || r.label; };
// The armed row's required params the record does not give and the reader has not typed.
function abMissing(key) {
  const b = AB.bars[key], a = AB.armed[key], r = a && abRow(a.name), vals = AB.vals[key] || {};
  return r ? r.params.filter((p) => p.required && !(p.name in b.fixed) && !String(vals[p.name] || "").trim()).map((p) => p.name) : [];
}

function actBar(key, names, fixed = {}, after = null, opts = {}) {
  AB.bars[key] = { names, fixed, after, opts };
  abLoad();
  return actSlot(key);
}
// Where a bar shows; empty (and not drawn, app.css) for a page's own control until it asks.
const actSlot = (key) => `<span class="abar" data-abar="${esc(key)}">${abInner(key)}</span>`;

// Row `name` armed from a page's own control, which draws actSlot(key) where the question goes.
function actAsk(key, name, fixed = {}, after = null, opts = {}) {
  if (abBusy(key) || (opts.lock && mutating(opts.lock))) return;
  abForget(key);
  AB.bars[key] = { names: [], fixed, after, opts };
  abArm(key, name);
  abLoad();
  abRedraw(key);
}
function abArm(key, name) {
  const draft = AB.bars[key].opts.draft;
  AB.armed[key] = { name, twice: false };
  if (draft && !AB.vals[key]) AB.vals[key] = { ...draft };
}

// A write whose control is its own confirm: one click to make, one click to put back.
const actSend = (o) => mutate({ ...o, params: { ...o.params, confirm: true } });

function abInner(key) {
  const b = AB.bars[key];
  if (!b) return "";
  if (!AB.rows) {
    return AB.err ? abErr() + `<button class="btn sm" data-abretry${AB.read ? " disabled>Retrying" : ">Retry"}</button>` : "";
  }
  const o = b.opts, busy = abBusy(key), a = AB.armed[key];
  const label = (r) => esc(abLabel(b, r));
  const danger = (r) => (r.danger || o.danger ? " danger" : "");
  let h;
  if (a && !abRow(a.name)) {
    h = errPanel(`The action table has no row ${a.name}: reload the page.`, { cls: "msg" }) + `<button class="btn sm" data-abno>Cancel</button>`;
  } else if (a) {
    const r = abRow(a.name);
    const vals = AB.vals[key] || {};
    const inputs = r.params.filter((p) => !(p.name in b.fixed)).map((p) => {
      const name = esc(`${p.name} (${p.required ? "required" : "optional"})`), vs = o.pick?.[p.name];
      if (vs) return `<select class="abin" data-abin="${esc(p.name)}" aria-label="${name}"><option value="">${name}</option>${vs.map((v) =>
        `<option${vals[p.name] === v ? " selected" : ""}>${esc(v)}</option>`).join("")}</select>`;
      return `<input class="abin" data-abin="${esc(p.name)}"${p.kind === "number" ? ' inputmode="decimal"' : ""} value="${esc(vals[p.name] || "")}" placeholder="${name}" aria-label="${name}">`;
    }).join(" ");
    const ask = o.ask ? esc(o.ask) : `${label(r)}? This will ${esc(r.describe)}.`;
    h = `<span class="capask">${[(a.twice ? "Sure? " : "") + ask, inputs,
      `<button class="btn sm${danger(r)}" data-abgo${pendingAttrs(abPend(key), { lock: o.lock, off: abMissing(key).length > 0 })}>Yes, ${label(r).toLowerCase()}</button>`,
      `<button class="btn sm" data-abno ${busy ? "disabled" : ""}>Cancel</button>`].filter(Boolean).join(" ")}</span>`;
  } else {
    h = b.names.map(abRow).filter((r) => r && (!o.on || r.on === o.on)).map((r) =>
      `<button class="btn sm${danger(r)}" data-abn="${esc(r.name)}" title="${esc(r.describe)}"${o.lock ? pendingAttrs(abPend(key), { lock: o.lock }) : busy ? " disabled" : ""}>${label(r)}</button>`).join(" ");
  }
  return h + abMsg(key);
}

// What a bar last said: its error panel, or its message and the run output under it. A page that
// shows the answer with no bar left (Resend once the spool is empty) draws it through this too.
function abMsg(key) {
  const m = AB.msg[key];
  if (!m) return "";
  return m.err ? errPanel(m.text, { cls: "msg" }) : `<div class="msg">${esc(m.text)}</div>${m.out ? `<pre class="joblog">${esc(m.out)}</pre>` : ""}`;
}

// A page's redraw of a part that holds a bar: an armed row's input being typed into keeps its
// focus and caret (its value is in AB.vals already).
function abKeep(draw) {
  const f = document.activeElement, bar = f && f.dataset && f.dataset.abin && f.closest("[data-abar]");
  const at = bar && { key: bar.dataset.abar, p: f.dataset.abin, s: f.selectionStart };
  draw();
  if (!at) return;
  const again = document.querySelector(`[data-abar="${CSS.escape(at.key)}"] [data-abin="${CSS.escape(at.p)}"]`);
  // A select (opts.pick) has no caret to put back.
  if (again) { again.focus(); if (typeof again.setSelectionRange === "function") again.setSelectionRange(at.s, at.s); }
}

// A page switch (app.js setTab) drops the bars no longer on the page, so a page open for days does
// not keep one entry per due line or item it ever drew. A bar with state (armed, typed, running or
// saying something) stays, and so does one drawn in the document or in a paint a select in use is
// holding (ui.js PAINT_HELD): those are the only places a bar's HTML waits, and actBar writes the
// entry again each time it builds one, so no bar is ever shown without its entry.
function abPrune() {
  // Before the rows are read a part its page draws (opts.draw) may hold no bar yet, and the read's
  // abRedrawAll draws it through its entry, so nothing is dropped until then.
  if (!AB.rows) return;
  const drawn = new Set([...document.querySelectorAll("[data-abar]")].map((el) => el.dataset.abar));
  // A held paint is HTML, so its keys are compared as actBar escaped them.
  const held = new Set([...PAINT_HELD.values()].flatMap((p) => [...p.html.matchAll(/data-abar="([^"]*)"/g)].map((m) => m[1])));
  for (const key of Object.keys(AB.bars)) {
    if (!(AB.armed[key] || AB.vals[key] || mutating(abPend(key)) || AB.msg[key] || drawn.has(key) || held.has(esc(key)))) delete AB.bars[key];
  }
}

function abRedraw(key) {
  const draw = AB.bars[key] && AB.bars[key].opts.draw;
  if (draw) draw(); else abPaint(key);
}
const abPaint = (key) => document.querySelectorAll(`[data-abar="${CSS.escape(key)}"]`).forEach((el) => { el.innerHTML = abInner(key); });
// Every bar on the page, in one scan: the rows' read (or its failure) changes all of them. A part
// its page draws (opts.draw) may hold no bar before the rows are read, so it is drawn again once
// they are; after a failed read it is not, so its redraw starts no read of its own.
function abRedrawAll() {
  document.querySelectorAll("[data-abar]").forEach((el) => { el.innerHTML = abInner(el.dataset.abar); });
  if (AB.rows) new Set(Object.values(AB.bars).map((b) => b.opts.draw).filter(Boolean)).forEach((d) => d());
}

const AB_TARGET_MAX = 60;
async function abRun(key) {
  const b = AB.bars[key], a = AB.armed[key], r = a && abRow(a.name);
  if (!r || abBusy(key)) return;
  // The server refuses a row without its required params, so a blank one is said here instead.
  const missing = abMissing(key);
  if (missing.length) { AB.msg[key] = { text: `Type ${missing.join(" and ")} first.`, err: true }; abRedraw(key); return; }
  // Only the row's own params: one bar can hold a runner's rows and the all-runners Reload.
  const typed = Object.entries(AB.vals[key] || {}).map(([k, v]) => [k, String(v || "").trim()]);
  const given = { ...Object.fromEntries(typed), ...b.fixed }, body = { confirm: true };
  for (const p of r.params) if (String(given[p.name] || "").trim()) body[p.name] = given[p.name];
  // A target that is a whole line is already on the record.
  const on = String(body.target || ""), what = abLabel(b, r) + (on && on.length <= AB_TARGET_MAX ? ` (${on})` : "");
  const run = mutate({ action: r.name, params: body, pending: abPend(key), after: b.opts.until, invalidates: b.opts.invalidates, throws: true });
  AB.msg[key] = { text: `${what}: running.` };
  abRedraw(key);
  let told = null;
  try {
    const out = await run;
    abForget(key);
    if (b.opts.done) told = b.opts.done(out);
    else AB.msg[key] = { text: `${what}: done.`, out: out && out.output };
  } catch (e) {
    // Refused: the confirm stays armed with what was typed, for another try; a twice row asks its
    // "Sure?" again before that try.
    if (b.opts.fail && b.opts.fail(e.message)) abForget(key);
    else AB.msg[key] = { text: `${what} failed. ${e.message}`, err: true };
    if (AB.armed[key]) AB.armed[key].twice = false;
  }
  abRedraw(key);
  await told;
  if (b.after) b.after();
}

// Bar `key` starts clean: nothing armed, typed or said.
const abForget = (key) => { for (const kept of [AB.armed, AB.vals, AB.msg]) delete kept[key]; };

// A press on bar `key`: d is the button's dataset (abn picks a row, abgo is its Yes, abno Cancel,
// abretry reads the rows again after a failed read).
function abPress(key, d) {
  if (d.abretry !== undefined) { abLoad(); abRedrawAll(); return; }
  if (!AB.bars[key]) return;
  // Cancel drops what was typed too, so it never lands in the next row armed here.
  if (d.abno !== undefined) abForget(key);
  else if (d.abn) {
    const r = abRow(d.abn);
    if (!r) return;
    delete AB.msg[key];
    abArm(key, r.name);
    // A row that asks nothing runs on the press, unless it needs a param the record does not
    // give: then it arms, so the reader can type it (Add label).
    const typed = r.params.some((p) => p.required && !(p.name in AB.bars[key].fixed));
    if (r.confirm === "no" && !typed) { abRun(key); return; }
  } else if (d.abgo !== undefined) {
    const a = AB.armed[key], r = a && abRow(a.name);
    if (r && r.confirm === "twice" && !a.twice && !abMissing(key).length) a.twice = true;
    else { abRun(key); return; }
  }
  abRedraw(key);
}
document.addEventListener("click", (e) => {
  const t = e.target.closest && e.target.closest("[data-abn], [data-abgo], [data-abno], [data-abretry]");
  const bar = t && t.closest("[data-abar]");
  if (bar) abPress(bar.dataset.abar, t.dataset);
});
// Typing into an armed row's input: kept by bar and param, and its Yes enabled once every required
// param is typed, in place, so the input keeps its focus.
function abType(t) {
  const bar = t.dataset && t.dataset.abin && t.closest("[data-abar]");
  if (!bar) return;
  const key = bar.dataset.abar;
  (AB.vals[key] ||= {})[t.dataset.abin] = t.value;
  const yes = bar.querySelector("[data-abgo]");
  if (yes) yes.disabled = abBusy(key) || abMissing(key).length > 0;
}
document.addEventListener("input", (e) => abType(e.target));
