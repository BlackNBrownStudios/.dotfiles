"use strict";
// Projects' Ladder inner tab (stages.md at a glance), over departments.js's Coverage: the Gate,
// Filer and Kinds tiles and Projects by stage (/api/stages) and the Requirements of every stage
// (/api/stages/requirements), each a page hub_core::stages::page describes and page.js draws, the
// one the hub TUI draws. Each table keeps its own view keys (l and r prefixed) because the list
// keeps the plain ones. A project row opens its Stage page (projects.js pOpenKey).

const lShown = () => st.tab === "projects" && !pst.open && pTab() === "ladder";

// A Ladder table: a page answer page.js draws, shown while the Ladder is.
const lTab = (o, head = "") => tblTab({ ...o, tab: "projects", shown: lShown, ...viewFirstTab(head) });

const ladst = lTab({
  id: "p-lad", el: "p-lstages", pre: "l", api: "/api/stages", hint: "search, or stage:dev type:game",
  wait: "Reading the nightly stage pass...", got: (t) => pCountSet("ladder", t.data?.failing),
}, pageHead("", "Ladder"));

const reqst = lTab({
  id: "p-req", el: "p-lreqs", pre: "r", api: "/api/stages/requirements", hint: "search, or stage:prod check:human applies:game",
  wait: "Reading stages.md...",
});

// Both tables read while the tab shows (a show within the stale time draws what is held), and
// again on a new stages.json (the `stages` event).
const ladQ = tblReads([ladst, reqst], { tab: "projects-ladder", kinds: ["stages"] });
function lRead() {
  if (lShown()) ladQ.show();
}
