"use strict";
// The card hub_core::cards::Card words, drawn the way Home's grid draws it. Needs ui.js's esc and
// NO_DATA.

// One card per tab, as hub_core::cards words it: the big number in the card's hue, the bar of
// its counted states, the labelled counts and its headed lists of rows. The title and the arrow open
// the tab; a count opens the rows it counts, and a look-first row its record, when it has one.
// Each piece's hue is its tone (hub_core::vocab::Level), the word under the bar its tone's.
const TONE_SAYS = { ok: "ok", warn: "needs a look", bad: "broken", neutral: NO_DATA };
function cardHtml(c) {
  const to = esc(c.link);
  const total = c.bar.reduce((n, s) => n + s.n, 0);
  const bar = total ? c.bar.map((s) => `<i class="${toneClass(s.tone)}" style="flex:${s.n}"></i>`).join("") : "<i></i>";
  const parts = c.parts.map((p) => `<a class="kp" href="${p.link ? esc(p.link) : to}"><span>${esc(p.label)}</span><b class="${toneClass(p.tone)}">${esc(p.value)}</b></a>`).join("");
  const row = (f) => `<a class="kf" href="${esc(f.link || c.link)}"><span><b>${esc(f.text)}</b>${f.sub ? `<small>${esc(f.sub)}</small>` : ""}</span>${f.tone !== "ok" ? `<em class="${toneClass(f.tone)}">${TONE_SAYS[f.tone]}</em>` : ""}</a>`;
  const lists = c.lists.filter((l) => l.rows.length).map((l) => `<div class="kl"><div class="kfh">${esc(l.head)}</div>${l.rows.map(row).join("")}</div>`).join("");
  return `<section class="kcard" data-card="${esc(c.tab)}">` +
    `<a class="kt" href="${to}" title="${esc(c.counted)}">${esc(c.title)}<span aria-hidden="true">-&gt;</span></a>` +
    `<div class="kbig ${toneClass(c.tone)}">${esc(c.big)}<span class="ku">${esc(c.unit)}</span></div>` +
    `<div class="kbar" title="${esc(TONE_SAYS[c.tone])}">${bar}</div>` +
    (parts ? `<div class="kparts">${parts}</div>` : "") +
    (c.error ? `<div class="cline warn">${esc(c.error)}</div>` : "") +
    lists + "</section>";
}

// Home's grid packed (app.css .kgrid.packed): each card spans its own height plus the column gap in
// 1px rows, so it starts one gap under the card above it, not under the tallest card of a row.
// packCards measures every card and writes its span before the grid takes .packed, in the draw's
// own task, so no frame and no screenshot ever shows 1px rows without spans (cards stacked over
// each other and over Vitals and Needs you). A grid drawn while hidden has no heights yet: it stays
// unpacked and holds its tab's drawn mark (ui.js drawnHold) until its observer packs it. The
// observer then respans the cards whenever a height changes, a width change that rewraps one included.
let cardPacker = null;
function packSpans(grid) {
  const cards = [...grid.querySelectorAll(".kcard")];
  if (!cards.length) return true;
  const tall = cards.map((c) => c.getBoundingClientRect().height);
  if (tall.some((h) => !h)) return false;
  const gap = parseFloat(getComputedStyle(grid).columnGap) || 0;
  cards.forEach((c, i) => { c.style.gridRowEnd = `span ${Math.ceil(tall[i] + gap)}`; });
  grid.classList.add("packed");
  return true;
}
function packCards(root) {
  cardPacker?.disconnect();
  cardPacker = null;
  drawnHold.delete(root.id);
  // Every grid on the page: Home has one, the Overview one per section.
  const grids = [...root.querySelectorAll(".kgrid")];
  if (!grids.length) return;
  const packAll = () => grids.map(packSpans).every(Boolean);
  const packed = packAll();
  if (typeof ResizeObserver !== "function") return;
  if (!packed) drawnHold.add(root.id);
  cardPacker = new ResizeObserver(() => { if (packAll() && drawnHold.delete(root.id)) drawnCheck(); });
  for (const c of root.querySelectorAll(".kgrid .kcard")) cardPacker.observe(c);
}
