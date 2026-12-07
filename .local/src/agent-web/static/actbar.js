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
// own; opts.label a button's in place of its row's; opts.on keeps only the rows on that record
// (a page that names a state's rows before they are read); opts.pick a param's choices, drawn as a
// select in place of its input (a move's accounts); opts.draw the page's own redraw of the part
// holding the bar, run in place of redrawing the bar alone (a part drawn differently while armed).
// A row's other params are inputs while it is armed. The bar keeps its state by key, so a page that redraws it mid-confirm keeps the confirm.

const AB = { rows: null, loading: false, bars: {}, armed: {}, vals: {}, busy: {}, msg: {} };
// The rows, read once; a failed read (a restart, a 401 before sign-in) is read again by the next
// bar drawn, so bars come back with the page's next refresh.
function abLoad() {
  if (AB.rows || AB.loading) return;
  AB.loading = true;
  api("/api/action").then((r) => { AB.rows = Array.isArray(r) ? r : null; Object.keys(AB.bars).forEach(abRedraw); })
    .catch((e) => console.warn(e)).finally(() => { AB.loading = false; });
}
abLoad();

const abRow = (n) => (AB.rows || []).find((r) => r.name === n);

function actBar(key, names, fixed = {}, after = null, opts = {}) {
  AB.bars[key] = { names, fixed, after, opts };
  abLoad();
  return `<span class="abar" data-abar="${esc(key)}">${abInner(key)}</span>`;
}

function abInner(key) {
  const b = AB.bars[key];
  if (!b || !AB.rows) return "";
  const busy = !!AB.busy[key], a = AB.armed[key], m = AB.msg[key];
  const label = (r) => esc(b.opts.label || r.label);
  let h;
  if (a) {
    const r = abRow(a.name);
    const vals = AB.vals[key] || {};
    const pick = (p, vs) => `<select class="abin" data-abin="${esc(p.name)}"><option value="">${esc(p.name)}</option>${vs.map((v) =>
      `<option${vals[p.name] === v ? " selected" : ""}>${esc(v)}</option>`).join("")}</select>`;
    const inputs = r.params.filter((p) => !(p.name in b.fixed)).map((p) => b.opts.pick?.[p.name] ? pick(p, b.opts.pick[p.name]) :
      `<input class="abin" data-abin="${esc(p.name)}" value="${esc(vals[p.name] || "")}" placeholder="${esc(p.name)}${p.required ? "" : " (optional)"}">`).join(" ");
    const ask = b.opts.ask ? esc(b.opts.ask) : `${label(r)}? This will ${esc(r.describe)}.`;
    h = `<span class="capask">${[(a.twice ? "Sure? " : "") + ask, inputs,
      `<button class="btn sm${r.danger ? " danger" : ""}" data-abgo ${busy ? "disabled" : ""}>Yes, ${label(r).toLowerCase()}</button>`,
      `<button class="btn sm" data-abno ${busy ? "disabled" : ""}>Cancel</button>`].filter(Boolean).join(" ")}</span>`;
  } else {
    h = b.names.map(abRow).filter((r) => r && (!b.opts.on || r.on === b.opts.on)).map((r) =>
      `<button class="btn sm${r.danger ? " danger" : ""}" data-abn="${esc(r.name)}" title="${esc(r.describe)}" ${busy ? "disabled" : ""}>${label(r)}</button>`).join(" ");
  }
  if (m) h += m.err ? errPanel(m.text, { cls: "msg" }) : `<div class="msg">${esc(m.text)}</div>`;
  return h;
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

function abRedraw(key) {
  const draw = AB.bars[key] && AB.bars[key].opts.draw;
  if (draw) { draw(); return; }
  document.querySelectorAll(`[data-abar="${CSS.escape(key)}"]`).forEach((el) => { el.innerHTML = abInner(key); });
}

async function abRun(key) {
  const b = AB.bars[key], a = AB.armed[key], r = a && abRow(a.name);
  if (!r || AB.busy[key]) return;
  // Only the row's own params: one bar can hold a runner's rows and the all-runners Reload.
  const given = { ...(AB.vals[key] || {}), ...b.fixed }, body = { confirm: true };
  for (const p of r.params) if (given[p.name]) body[p.name] = given[p.name];
  const what = `${b.opts.label || r.label}${body.target ? ` (${body.target})` : ""}`;
  delete AB.armed[key];
  AB.busy[key] = true;
  AB.msg[key] = { text: `${what}: running.` };
  abRedraw(key);
  try {
    const out = await post(`/api/action/${encodeURIComponent(r.name)}`, body);
    AB.msg[key] = { text: `${what}: done.${out && out.output ? "\n" + out.output : ""}` };
    delete AB.vals[key];
  } catch (e) {
    AB.msg[key] = { text: `${what} failed. ${e.message}`, err: true };
  }
  delete AB.busy[key];
  abRedraw(key);
  if (b.after) b.after();
}

// A press on bar `key`: d is the button's dataset (abn picks a row, abgo is its Yes, abno Cancel).
function abPress(key, d) {
  if (d.abno !== undefined) delete AB.armed[key];
  else if (d.abn) {
    const r = abRow(d.abn);
    if (!r) return;
    delete AB.msg[key];
    AB.armed[key] = { name: r.name, twice: false };
    // A row that asks nothing runs on the press, unless it needs a param the record does not
    // give: then it arms, so the reader can type it (Add label).
    const typed = r.params.some((p) => p.required && !(p.name in AB.bars[key].fixed));
    if (r.confirm === "no" && !typed) { abRun(key); return; }
  } else if (d.abgo !== undefined) {
    const a = AB.armed[key], r = a && abRow(a.name);
    if (r && r.confirm === "twice" && !a.twice) a.twice = true;
    else { abRun(key); return; }
  }
  abRedraw(key);
}
document.addEventListener("click", (e) => {
  const t = e.target.closest && e.target.closest("[data-abn], [data-abgo], [data-abno]");
  const bar = t && t.closest("[data-abar]");
  if (bar) abPress(bar.dataset.abar, t.dataset);
});
document.addEventListener("input", (e) => {
  const t = e.target, bar = t.dataset && t.dataset.abin && t.closest("[data-abar]");
  if (bar) (AB.vals[bar.dataset.abar] ||= {})[t.dataset.abin] = t.value;
});
