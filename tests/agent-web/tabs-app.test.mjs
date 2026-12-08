// The page-wide reads on query.js (static/actbar.js, waiting.js, app.js) and the Projects tab, on
// the whole page tabkit.mjs loads: what this browser kept draws at once, before any read answers,
// and each path is read once.
import { test } from "node:test";
import assert from "node:assert/strict";
import { page, keptAndOnce } from "./tabkit.mjs";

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
  profile: "bnb", name: "keptproj", stage: "alpha", version: "v0.1.0", goal: "ship the menu",
  progress: { open: 2, done: 1, open_weight: 3, done_weight: 1, closed_7d: 1, closed_weight_7d: 1 },
  window: null, window_says: "", window_share: 0, window_cell: "-", due_cell: "-",
  requested: 0, inbox: 0, running: [], flight: { says: { role: "note", text: "In flight: 0" }, n: 0, level: "neutral", href: "#flow" }, waiting: 0, queued: 0, status: { headline: null, rows: [] }, status_date: "",
  doing: 0, hot: 0, net7d_cell: "-", growing: false, today: { shipped: 0, checks: 0 }, oldest: "-", summary: "", in_flight: false, pace: 0, ...o,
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
