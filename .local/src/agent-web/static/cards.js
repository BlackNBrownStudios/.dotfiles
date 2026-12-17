"use strict";
// The card hub_core::cards::Card words, drawn the way Home's grid draws it. Needs ui.js's esc and
// NO_DATA.

// One card per tab, as hub_core::cards words it: the big number in the card's hue, the bar of
// its counted states, the labelled counts and its headed lists of rows. The title and the arrow open
// the tab; a count opens the rows it counts, and a look-first row its record, when it has one.
// hub_core::cards::Card::drawn keeps ROWS_SHOWN rows across the lists; "+N more" opens the tab for the rest.
// Each piece's hue is its tone (hub_core::vocab::Level), the word under the bar its tone's.
const TONE_SAYS = { ok: "ok", warn: "needs a look", bad: "broken", neutral: NO_DATA };
function cardHtml(c) {
  const to = esc(c.link);
  const total = c.bar.reduce((n, s) => n + s.n, 0);
  const bar = total ? c.bar.map((s) => `<i class="${toneClass(s.tone)}" style="flex:${s.n}"></i>`).join("") : "<i></i>";
  const parts = c.parts.map((p) => `<a class="kp" href="${p.link ? esc(p.link) : to}"><span>${esc(shownFull(p.label))}</span><b class="${toneClass(p.tone)}">${esc(shownFull(p.value))}</b></a>`).join("");
  const row = (f) => `<a class="kf" href="${esc(f.link || c.link)}"><span><b>${esc(shownFull(f.text))}</b>${shownFull(f.sub) ? `<small>${esc(shownFull(f.sub))}</small>` : ""}</span>${f.tone !== "ok" ? `<em class="${toneClass(f.tone)}">${TONE_SAYS[f.tone]}</em>` : ""}</a>`;
  const lists = c.lists.filter((l) => l.rows.length).map((l) => `<div class="kl"><div class="kfh">${esc(shownFull(l.head))}</div>${l.rows.map(row).join("")}</div>`).join("");
  return `<section class="kcard" data-card="${esc(c.tab)}">` +
    `<a class="kt" href="${to}" title="${esc(shownFull(c.counted))}">${esc(c.title)}<span aria-hidden="true">-&gt;</span></a>` +
    `<div class="kbig ${toneClass(c.tone)}">${esc(shownFull(c.big))}<span class="ku">${esc(c.unit)}</span></div>` +
    `<div class="kbar" title="${esc(TONE_SAYS[c.tone])}">${bar}</div>` +
    (parts ? `<div class="kparts">${parts}</div>` : "") +
    (c.error ? `<div class="cline warn">${esc(shownFull(c.error))}</div>` : "") +
    lists + (c.more ? `<a class="kmore" href="${to}">+${c.more} more -&gt;</a>` : "") + "</section>";
}
