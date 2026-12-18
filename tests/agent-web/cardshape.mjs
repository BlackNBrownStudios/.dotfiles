// hub_core::cards::Card as served, for the tests that draw cards (home, overview): its words fields
// each a display::Shown, whatever plain words a test gives; a field already a Shown stays as it is.
const shown = (role, x) => (x == null || typeof x === "object" ? x : { role, text: x });
export const typedCard = (c) => ({ ...c, big: shown("note", c.big), counted: shown("note", c.counted), error: shown("note", c.error),
  parts: c.parts.map((p) => ({ ...p, label: shown("name", p.label), value: shown("note", p.value) })),
  lists: c.lists.map((l) => ({ ...l, head: shown("name", l.head), rows: l.rows.map((f) => ({ ...f, text: shown("name", f.text), sub: shown("sub", f.sub) })) })) });
