"use strict";

const GALLERY_STATES = [["Ready", "ok"], ["Waiting", "warn"], ["Failed", "bad"], ["Unknown", "neutral"]];
const GALLERY_FACTS = [["Project", "Sample project"], ["Item", "sample-item"], ["Read", "2026-12-31 12:00 UTC"], ["Summary", "A shared piece with enough text to check wrapping on a phone."]];
const GALLERY_TABLE = {
  id: "gallery-table",
  cols: [{ key: "name", name: "Piece", role: "lead" }, { key: "state", name: "State", role: "status", pill: true }, { key: "count", name: "Samples", role: "glance", num: true, named: true }],
  rows: GALLERY_STATES.map(([v, tone], i) => ({ cells: [{ v: `Sample record ${i + 1}` }, { v, tone }, { v: String(i + 1) }] })),
};

function galleryDraw() {
  const pills = GALLERY_STATES.map(([word, level]) => statePill(word, level));
  const detail = facts(GALLERY_FACTS);
  return pageHead("gallery", "Gallery", null, '<a class="btn" href="/">Agents</a>') +
    '<p class="muted">Sample data. Theme follows your browser light or dark setting.</p>' +
    secHead("gallery-card", "Card head") +
    `<div class="kb-card">${cardHead("Sample item ready for review", [pills[0]], "A sample card title")}${cardLine(["Sample project", "sample-item"])}</div>` +
    `<div class="kb-card">${cardHead("A long sample title checks wrapping when the gallery is opened in a narrow window", [pills[1]])}</div>` +
    secHead("gallery-facts", "Facts") + cfold("gallery-facts", "Record facts", detail, { "gallery-facts": true }) +
    secHead("gallery-pills", "Pills") + `<div class="pills">${pills.join("")}</div>` +
    secHead("gallery-folds", "Folds") +
    cfold("gallery-closed", "Closed detail", detail, {}) +
    cfold("gallery-open", "Open detail", detail, { "gallery-open": true }) +
    secHead("gallery-tables", "Tables") + viewTable(GALLERY_TABLE) +
    viewTable({ ...GALLERY_TABLE, id: "gallery-empty", rows: [], empty: { text: "No sample records. Add a record to populate this table." } });
}

$("gallery").innerHTML = galleryDraw();
