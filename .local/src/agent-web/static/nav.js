// The open tab's outline, listed under its button in the sidebar (docs/dashboards.md, Sidebar).
// A tab with inner tabs lists them by their layout titles (INNER_TABS) in strip order, the open one
// marked, and the open one's sections under it, always, a record's page (an open session) included;
// any other tab lists its sections. Sections are read off the page, each `sec-` anchor and its
// heading, so the list is what the board drew. Daily has its own nav and no anchors, so it lists
// nothing.
const outline = document.createElement("div");
outline.className = "outl";
let outlineKey = null;

function headingOf(e) {
  // A section's title is its heading's first text; a count or note after it sits in its own span.
  // A fold is titled only by a heading in its summary: a summary of plain words (the vitals tally)
  // is a line, not a title. A wrapper div has no title of its own, and an h2 inside it belongs to
  // something else.
  const h = e.matches("h2") ? e : e.matches("details") ? e.querySelector(":scope > summary > h2") : null;
  return h && h.firstChild ? h.firstChild.textContent.trim() : "";
}

// The sections on show: not in a hidden inner group (another inner tab's), not in a hidden pane of a
// record's page (a product's Legal, reached by its strip tab), and not a record's anchor (`data-rec`:
// an Archive day of Reports), which is where a link lands, not a section.
const shownSections = () => tabAnchors()
  .filter((e) => !e.closest?.("[data-in][hidden]") && !e.closest?.("[data-pin][hidden]") && !("rec" in (e.dataset || {})))
  .map((e) => [e.id.slice(4), headingOf(e)]).filter((x) => x[1]);

function drawOutline() {
  const secs = shownSections();
  const shown = secs.length >= 2 ? secs : [];
  const inner = INNER_TABS[st.tab] ? INNER_TABS[st.tab].tabs : null;
  const open = inner ? innerOf(st.tab, st.arg)[0] : "";
  const key = st.tab + open + JSON.stringify(shown);
  if (key === outlineKey) return; // a live repaint rarely changes the sections
  outlineKey = key;
  const secHtml = (cls) => shown.map(([id, title]) => `<button${cls} data-sec="${esc(id)}">${esc(title)}</button>`).join("");
  outline.innerHTML = !inner ? secHtml("") : inner.map(([id, title]) => id === open
    ? `<button data-inner="${esc(id)}" aria-current="true">${esc(title)}</button>` + secHtml(' class="sub"')
    : `<button data-inner="${esc(id)}">${esc(title)}</button>`).join("");
  // A site of one tab hides its button: the site switcher's marked link stands for it (assets.rs nav_html),
  // and its sections list under that link, the open site expanded in place among the others.
  const tab = $("tab-" + st.tab);
  (tab.hidden && document.querySelector("#tabs > .kb-site[aria-current]") || tab).after(outline);
}

outline.onclick = (e) => {
  // An inner tab opens through innerGo, as its strip button does. The strip sits at the top of the
  // board, but this entry can be clicked from deep in it, so it also scrolls the board to the top.
  // innerGo moves st.arg without always toggling a `hidden`, so the outline redraws its mark here.
  const t = e.target.closest("[data-inner]");
  if (t) {
    innerGo(st.tab, t.dataset.inner);
    const board = $(st.tab);
    if (board) board.scrollTop = 0;
    drawOutline();
    return;
  }
  const b = e.target.closest("[data-sec]");
  if (!b) return;
  st.section = b.dataset.sec;
  seekSection();
  st.section = null; // a repaint can have taken the anchor; the next paint must not jump there
};

// A board repaints its own HTML from many places, and a tab change toggles `hidden`; one
// observer sees both, coalesced so a burst of repaints reads the page once.
let outlinePending = false;
new MutationObserver(() => {
  if (outlinePending) return;
  outlinePending = true;
  requestAnimationFrame(() => { outlinePending = false; drawOutline(); });
}).observe($("main"), { childList: true, subtree: true, attributes: true, attributeFilter: ["hidden"] });
drawOutline();
