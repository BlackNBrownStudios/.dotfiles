// The page-wide reads on query.js (static/actbar.js, waiting.js, app.js) and the Projects tab, on
// the whole page tabkit.mjs loads: what this browser kept draws at once, before any read answers,
// and each path is read once.
import { test } from "node:test";
import assert from "node:assert/strict";
import { page, keptAndOnce } from "./tabkit.mjs";
import { FIXTURES } from "./phone/fixtures.mjs";

const ROW = (name, label) => ({ name, label, describe: label, params: [], confirm: "" });
const count = (p, path) => p.sent.filter((x) => x.split("?")[0] === path).length;

test("the action bar draws from the kept rows at once, and the page reads /api/action once", async () => {
  const p = page({ kept: { "/api/action": [ROW("kept-row", "Kept row")] } });
  assert.equal(p.run("abRow('kept-row') && abRow('kept-row').label"), "Kept row", "the kept rows are the bar's before the read answers");
  assert.match(p.run(`actBar("t:1", ["kept-row"], {})`), /Kept row/, "a bar drawn now draws its button");
  assert.equal(count(p, "/api/action"), 1);
  await p.answer({ "/api/action": [ROW("fresh-row", "Fresh row")] });
  assert.equal(p.run("abRow('fresh-row') && abRow('fresh-row').label"), "Fresh row", "the read's rows replace the kept ones");
  assert.equal(p.run("abRow('kept-row')"), undefined);
  p.run(`actBar("t:2", ["fresh-row"], {}); abLoad()`);
  await p.show("home");
  assert.equal(count(p, "/api/action"), 1, "bars drawn after it and a tab shown read it no more");
  // NEGATIVE CONTROL: nothing kept, so a bar has nothing to draw until the read lands.
  const cold = page();
  assert.equal(cold.run("AB.rows"), null);
  assert.doesNotMatch(cold.run(`actBar("t:1", ["kept-row"], {})`), /Kept row/);
});

test("the waiting badge draws the kept count at once, a failed re-read keeps it, and refreshes share one read", async () => {
  const p = page({ kept: { "/api/home/waiting": { count: 7, sessions: 2, href: "#home" } } });
  assert.equal(p.el("ask-badge").innerHTML, '<span class="kb-badge">7</span>', "the kept count, before any read");
  assert.equal(p.el("wait-badge").innerHTML, '<span class="kb-badge">2</span>');
  const from = p.sent.length;
  p.run("refreshWaiting(); refreshWaiting()");
  await p.settle();
  assert.deepEqual(p.reads(from), ["/api/home/waiting"], "two refreshes while one read is out share it");
  await p.answer({ "/api/home/waiting": 502 });
  assert.equal(p.run("st.waiting.count"), 7, "a failed re-read keeps the count held");
  p.run("refreshWaiting()");
  await p.answer({ "/api/home/waiting": { count: 3, sessions: 1, href: "#home" } });
  assert.equal(p.el("ask-badge").innerHTML, '<span class="kb-badge">3</span>');
  // NEGATIVE CONTROL: with nothing kept the badge is blank until the first answer, and a failed one is `?`.
  const cold = page();
  assert.equal(cold.el("ask-badge").innerHTML, "");
  cold.run("refreshWaiting()");
  await cold.answer({ "/api/home/waiting": 502 });
  assert.match(cold.el("ask-badge").innerHTML, />\?</);
});

test("Log Day's waiting tile takes its link when the waiting read lands after the day's record", async () => {
  const p = page();
  const rec = { date: "2026-11-05", live: true, merged: [], open: [], waiting: {}, waiting_total: 2, counts: { merged: 0, repos: 0, open: 0, nightly: 0, asks: 2 } };
  p.run(`st.tab = "log"; st.arg = "day"; lst.rec = ${JSON.stringify(rec)}; renderLog()`);
  const linked = /<a class="kb-tile" href="#home"/;
  assert.doesNotMatch(p.el("log-day").innerHTML, linked, "not read yet, so it links nowhere");
  p.run("refreshWaiting()");
  await p.answer({ "/api/home/waiting": { count: 2, sessions: 0, href: "#home" } });
  assert.match(p.el("log-day").innerHTML, linked);
});

test("the sidebar's sessions come from the kept /api/agents at once, and a refresh during a read reads once more after it", async () => {
  const p = page({ kept: { "/api/agents": [{ target: "lab:k-1", short: "k-1", session: "s1", items: [] }] } });
  assert.equal(p.run("st.agents.map((a) => a.target).join()"), "lab:k-1");
  const from = p.sent.length;
  p.run("refreshAgents()");
  await p.settle();
  p.run("refreshAgents()");
  await p.settle();
  assert.deepEqual(p.reads(from).filter((x) => x === "/api/agents"), ["/api/agents"], "the second asks while the first is out");
  await p.answer({ "/api/agents": [{ target: "lab:n-2", short: "n-2", session: "s2", items: [] }] }, []);
  assert.equal(p.reads(from).filter((x) => x === "/api/agents").length, 2, "and gets one read after it lands, as the event storm's trailing read");
  assert.equal(p.run("st.agents.map((a) => a.target).join()"), "lab:n-2");
});

// hub_core::projects as sent, as tests/agent-web/projects.test.mjs builds it.
const card = (o) => ({
  profile: "bnb", name: "keptproj", stage: "alpha", version: "v0.1.0", goal: { role: "note", text: "ship the menu" },
  progress: { open: 2, done: 1, open_weight: 3, done_weight: 1, closed_7d: 1, closed_weight_7d: 1 },
  window: null, window_says: "", window_share: 0, window_cell: "-", due_cell: "-",
  requested: 0, inbox: 0, running: [], flight: { says: { role: "note", text: "In flight: 0" }, n: 0, level: "neutral", href: "#flow" }, waiting: 0, queued: 0, status: { headline: null, rows: [] }, status_date: "",
  doing: 0, hot: 0, net7d_cell: "-", growing: false, today: { shipped: 0, checks: 0 }, oldest: "-", summary: [], in_flight: false, pace: 0, ...o,
});
const projects = (name) => {
  const cards = [card({ name })];
  return {
    cards, unlinked: [], errors: [],
    table: { q: "", state: "", sort: "", dir: "desc", total: 1, shown: 1, states: [{ name: "all", n: 1 }], facets: [],
      columns: ["project", "state", "profile", "stage"].map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" })) },
  };
};

test("Projects draws the kept list at once, reads it once, and a show again within the stale time reads nothing", async () => {
  const { p } = await keptAndOnce({
    tab: "projects", kept: { "/api/projects": projects("keptproj") }, shows: "p-cards", want: "keptproj",
    reads: ["/api/projects"], fresh: { "/api/projects": projects("freshproj") },
  });
  assert.match(p.el("p-cards").innerHTML, /freshproj/, "the read's answer replaced the kept one");
});

test("an opened project's page is the kept page at once while its one read runs, and a failed read keeps it", async () => {
  // pReadPage alone, off the Projects tab, so the fixture need not be a whole page to draw.
  const pg = { next_says: "keptpage gate" };
  const p = page({ kept: { "/api/projects/keptproj/page": pg } });
  const from = p.sent.length;
  p.run(`pReadPage("keptproj")`);
  assert.equal(p.run(`pst.page.keptproj && pst.page.keptproj.data.next_says`), "keptpage gate", "the kept page is the card's before its read answers");
  assert.deepEqual(p.reads(from), ["/api/projects/keptproj/page"]);
  await p.answer({ "/api/projects/keptproj/page": 502 });
  assert.equal(p.run(`pst.page.keptproj.data.next_says`), "keptpage gate", "a failed read keeps the page held");
  assert.match(p.run(`pst.page.keptproj.err`), /502/);
  p.run(`delete pst.page.keptproj; pReadPage("keptproj")`);
  await p.answer({ "/api/projects/keptproj/page": { next_says: "fresh gate" } });
  assert.equal(p.run(`pst.page.keptproj.data.next_says`), "fresh gate", "an open reads it again and takes the answer");
});

test("a null session-options answer is no accounts, never a throw", async () => {
  const p = page();
  p.run("var __warned = []; console = { ...console, warn: (e) => __warned.push(String(e && e.message || e)) }");
  await p.answer({ "/api/session-options": null });
  assert.deepEqual(JSON.parse(p.run("JSON.stringify(st.accounts)")), []);
  assert.deepEqual(JSON.parse(p.run("JSON.stringify(__warned.filter((w) => /accounts/.test(w)))")), [], "nothing warned about the answer");
});

// The open conversation, read whole at end 2 (app.js load), ready for new events (loadNewer).
async function convo() {
  const p = page();
  await p.answer({});
  p.run(`st.sel = { target: "hub/a:1", session: "s1" }; st.view = "transcript"; load()`);
  await p.answer({ "/api/transcript": { start: 0, end: 2, events: [] } });
  return p;
}
const NEWER = (at) => `/api/transcript?t=hub%2Fa%3A1&after=${at}`;

test("new events read from the last end drawn: a storm while one read is out costs one more read, from where that one ended", async () => {
  const p = await convo();
  const from = p.sent.length;
  p.run("loadNewer(); loadNewer(); loadNewer()");
  await p.settle();
  assert.deepEqual(p.reads(from), [NEWER(2)], "one read out for three events");
  await p.answer({ [NEWER(2)]: { start: 2, end: 4, events: [] }, [NEWER(4)]: { start: 4, end: 4, events: [] } });
  assert.deepEqual(p.reads(from), [NEWER(2), NEWER(4)], "one trailing read from the end the first brought, then none");
  assert.equal(p.run("st.end"), 4);
  p.run("loadNewer()");
  await p.settle();
  assert.deepEqual(p.reads(from).slice(2), [NEWER(4)], "the next event reads again from the end drawn");
});

test("a read of new events that lands unmarked leaves nothing to read: a later stale mark or show never reads the old end and reloads", async () => {
  const p = await convo();
  p.run("loadNewer()");
  await p.answer({ [NEWER(2)]: { start: 2, end: 4, events: [] } });
  const from = p.sent.length;
  p.run(`queryStale("${NEWER(2)}#newer"); showView("transcript")`);
  await p.settle();
  assert.deepEqual(p.reads(from), [], "no read of the old end, so no whole-conversation reload");
  assert.equal(p.run("st.end"), 4);
});

test("a failed read of new events says so under the conversation, and the next read that lands clears it", async () => {
  const p = await convo();
  p.run("loadNewer()");
  await p.answer({ [NEWER(2)]: 500 });
  assert.match(p.el("newer-err").innerHTML, /Newer events not read/);
  p.run("loadNewer()");
  await p.answer({ [NEWER(2)]: { start: 2, end: 3, events: [] } });
  assert.equal(p.el("newer-err").innerHTML, "");
  assert.equal(p.run("st.end"), 3);
});

test("a read of new events never takes the whole conversation's entry, its path or its read out", async () => {
  const p = await convo();
  p.run("loadNewer()");
  await p.settle();
  assert.equal(p.run(`queryPeek("/api/transcript").path`), "/api/transcript?t=hub%2Fa%3A1", "the whole read's entry keeps its own path");
  assert.equal(p.run(`queryPeek("/api/transcript").fetching`), 0, "and no read of another path is out on it");
});

// A one-off read beside a tab's view has its own entry (query.js `#name`): Daily's kept note and
// the Board's view never become a report's body or one row's lookup.
test("a report's body read never takes Daily's /api/focus: Daily's read out lands and its kept note stays its own", async () => {
  const p = page();
  await p.answer({});
  p.run(`query("/api/focus?t=daily", { stale: 0, keep: true })`);
  p.run(`readBody({ id: "r1", target: "journal/refs/r1" })`);
  await p.answer({ "/api/focus?t=daily": { note: {}, sections: [] }, "/api/focus?t=journal": { note: {}, sections: [{ title: null, markdown: "report body" }] } });
  assert.equal(p.run(`queryPeek("/api/focus").path`), "/api/focus?t=daily");
  assert.equal(JSON.parse(p.store.get("aw:kept::/api/focus")).path, "/api/focus?t=daily", "the browser keeps Daily's note, not the report");
  assert.match(p.run(`rps.body.r1.html`), /report body/);
});

test("Home's one-row lookup never takes the Board's /api/board view", async () => {
  const p = page();
  await p.answer({});
  p.run(`query("/api/board?q=state%3Aopen", { stale: 0, keep: true }); hst.close["t-1"] = { why: "done" }; closeSheetRow("t-1", "p")`);
  await p.answer({ "/api/board?q=state": { rows: [{ id: "b-1" }] }, "/api/board?q=id": { rows: [] } });
  assert.equal(p.run(`queryPeek("/api/board").path`), "/api/board?q=state%3Aopen");
  assert.equal(p.run(`queryPeek("/api/board").data.rows[0].id`), "b-1");
  assert.match(p.run(`hst.close["t-1"].err`), /not open/, "the lookup still found no open row");
});

test("only Home reads the parked asks: another tab, the stream opening and an asks event never do", async () => {
  const p = page();
  await p.show("schedules");
  p.run(`connect(); es.onopen(); dispatch({ kind: "asks" }); dispatch({ kind: "resync" })`);
  await p.settle();
  assert.equal(count(p, "/api/asks/parked"), 0, "off Home the parked list is never read: its uncached agent-ask would hold the page's drawn mark");
  await p.show("home");
  assert.equal(count(p, "/api/asks/parked"), 1, "Home's show reads it, once");
  const table = { ...FIXTURES["/api/asks/parked"].table, total: 1, shown: 1 };
  await p.answer({ ...FIXTURES, "/api/asks/parked": { rows: [{ id: "a1", question: "q1" }], table } });
  assert.equal(p.run(`pkd.data.rows[0].id`), "a1", "and the Parked fold takes the answer");
  p.run(`dispatch({ kind: "sessions" }); dispatch({ kind: "queue" })`);
  await p.settle();
  assert.equal(count(p, "/api/asks/parked"), 1, "on Home a sessions or queue event re-reads Home, never the parked list");
  await p.answer(FIXTURES);
  p.run(`dispatch({ kind: "asks" })`);
  await p.settle();
  assert.equal(count(p, "/api/asks/parked"), 2, "an asks event reads it again");
  await p.answer(FIXTURES);
  p.run(`conn.down = 1; es.onopen()`);
  await p.settle();
  assert.equal(count(p, "/api/asks/parked"), 3, "and so does the stream reopening after a drop, which may have lost one");
});

test("parking an ask drops its row from a copy: the answer the Parked list drew from is never changed in place", async () => {
  const p = page();
  await p.answer({});
  p.run(`askst.open = true; pkd.refresh()`);
  const table = { total: 2, shown: 2, q: "", state: "", facets: [], states: [], columns: [] };
  await p.answer({ "/api/asks/parked": { rows: [{ id: "a1", question: "q1" }, { id: "a2", question: "q2" }], table } });
  p.run(`var __was = queryPeek("/api/asks/parked").data; parkAsk("a1", false)`);
  await p.settle();
  assert.deepEqual(JSON.parse(p.run(`JSON.stringify(__was.rows.map((a) => a.id))`)), ["a1", "a2"], "the answer read is as it came");
  assert.equal(p.run(`__was.table.total`), 2);
  assert.deepEqual(JSON.parse(p.run(`JSON.stringify(pkd.data.rows.map((a) => a.id))`)), ["a2"], "the list drawn lost the row");
  assert.equal(p.run(`pkd.data.table.total`), 1);
});

// Guard, not a fix: the outbox doc stays live (outbox.js sync says why a kept copy cannot work).
test("the outbox doc is read live and never kept in this browser", async () => {
  const p = page();
  await p.answer({});
  p.run("sync()");
  await p.settle();
  assert.ok(p.waiting().includes("/api/outbox"), "the doc is read");
  await p.answer({ "/api/outbox": { doc: { path: "/n/outbox.md", hash: "aa", text: "one", waiting: 1 }, handled: [], counts: "" } });
  assert.deepEqual([...p.store.keys()].filter((k) => k.endsWith(":/api/outbox")), []);
});

test("the tab-open counter sends one hit per tab or inner tab shown, and none for a view change on the open one", async () => {
  const p = page();
  await p.show("projects");
  await p.show("projects", "", "q=x");
  p.run(`innerGo("projects", "sprints"); innerGo("projects", "sprints")`);
  await p.show("home");
  await p.show("projects", "list");
  const hit = (tab, inner) => `/api/tab-hit?tab=${tab}&inner=${inner}`;
  assert.deepEqual(p.hits, [hit("projects", "list"), hit("projects", "sprints"), hit("home", ""), hit("projects", "list")]);
  // NEGATIVE CONTROL: an inner tab of a tab that is not open is no open of it.
  p.run(`innerGo("sessions", "runners")`);
  assert.equal(p.hits.length, 4);
  assert.ok(!p.sent.some((x) => x.startsWith("/api/tab-hit")), "a hit is no read of the tab's");
});

test("an automated browser's page view sends no hit to the tab-open counter", async () => {
  const p = page({ webdriver: true });
  await p.show("projects");
  p.run(`innerGo("projects", "sprints")`);
  await p.show("home");
  assert.deepEqual(p.hits, []);
  // NEGATIVE CONTROL: the same page in a browser a person drives counts the next open.
  p.ctx.navigator.webdriver = false;
  await p.show("projects", "list");
  assert.deepEqual(p.hits, ["/api/tab-hit?tab=projects&inner=list"]);
});
