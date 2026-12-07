"use strict";
// The Stack tab: what the agent system is made of, from /api/stack (hub_core::stack). One read
// holds five tables, one per inner tab: Flows, Skills, Agents (subagents), Hooks and Rules. Each keeps its
// own view keys under its prefix (STACK_TABLES) and the server filters and sorts. Runners are a
// count that links to Sessions' Runners, and a skill's spend links to Costs' by-skill cut: each of
// those has its home there (dashboards rule 2).

// Nothing here pushes: the stack changes by the PR, and the server folds reads inside two minutes.
const STACK_REFRESH_MS = 120e3;

// A column key as its header, the TUI's words (stacktab.rs); [text, class].
const FLOW_COLS = { flow: ["flow"], question: ["question"], source: ["source"], picture: ["picture"], checked: ["checked"], state: ["state"] };
const SKILL_COLS = { skill: ["skill"], category: ["category"], repo: ["repo"], calls: ["calls", "n"], runners: ["runners"], drift: ["drift"] };
const AGENT_COLS = { agent: ["agent"], model: ["model"], tools: ["tools"], repo: ["repo"] };
const HOOK_COLS = { harness: ["harness"], event: ["event"], matcher: ["matcher"], script: ["script"], from: ["from"], rules: ["rules", "n"] };
const RULE_COLS = { rule: ["rule"], kind: ["kind"], number: ["number"], confidence: ["confidence"], state: ["state"], source: ["source"] };

const stk = tblTab({
  tab: "stack", id: "stk", el: "stack", api: "/api/stack", hint: "search, or category:ops drift:deadpath -repo:private",
  lead: () => stackTop(stk.data),
  params: (p) => { for (const pre of Object.keys(STACK_TABLES)) for (const [k, v] of tblParams(st.views.stack, pre)) p.set(k, v); },
  head: (t) => stackHead(t.data), wrap: (html) => innerWrap("stack", "skills", `<div data-tbl="">${html}</div>${skillsFoot(stk.data)}`),
  body: (t) => skillsBody(t.data),
  draw: (html) => paint($("stack"), html + Object.values(STACK_TABLES).map((t) => t.html()).join("")),
});

// The other four tables of the one read: each draws its bar and rows in its inner tab, under its
// prefix's block so a search or sort routes to it. `inner` puts it in its inner tab; `foot` is what
// the inner tab holds under the table and its pager.
const stackTable = (pre, key, hint, body, inner, foot) => tblTab({
  tab: "stack", id: "stk-" + pre, el: "stack", pre, hint, refresh: () => stk.refresh(), render: () => stk.render(),
  table: () => stk.data?.[key]?.table, body: () => body(stk.data),
  wrap: (html) => inner(`<div data-tbl="${pre}">${html}</div>${foot ? foot(stk.data) : ""}`),
});
const STACK_TABLES = {
  f: stackTable("f", "flows", "search, or state:unchecked", (d) => flowsBody(d), (h) => innerWrap("stack", "flows", h)),
  g: stackTable("g", "agents", "search, or model:sonnet repo:public", (d) => agentsBody(d), (h) => innerWrap("stack", "agents", h)),
  k: stackTable("k", "hooks", "search, or event:PreToolUse harness:codex", (d) => hooksBody(d), (h) => innerWrap("stack", "hooks", h)),
  r: stackTable("r", "rules", "search, or kind:invariant state:moved", (d) => rulesBody(d), (h) => innerWrap("stack", "rules", h), (d) => ruleFiles(d)),
};
// A search or dropdown in use in one table keeps its focus: only that table repaints, and the
// others redraw (Alerts' three tables).
const stackPaint = stk.render;
stk.render = () => {
  const all = [stk, ...Object.values(STACK_TABLES)], busy = stk.data?.table && all.find((t) => t.repaint());
  if (!busy) { stackPaint(); return; }
  for (const t of all) if (t !== busy) t.redraw();
};

// The strip, each inner tab's count of rows that need a look (the server's `strip`) as its pill.
// The inner tabs' strip and the page head, which lead the tab before its first read too.
const stackTop = (d) => innerStrip("stack", [], d?.strip) + pageHead("", "Stack");

// Anything the tab could not read, above the open inner tab.
function stackHead(d) {
  let html = stackTop(d);
  if (stk.err) html += `<div class="panel down">${esc(stk.err)}</div>`;
  if ((d.errors || []).length) html += `<div class="panel down">${d.errors.map((e) => `<div>${esc(e)}</div>`).join("")}</div>`;
  return html;
}

// Under the Skills table: when the tab read, and where the runners that use a skill and a skill's
// spend live. A quiet foot line, so it does not lead every inner tab (dashboards.md).
const skillsFoot = (d) => (d ? readLine(d.at, `<a href="${hrefTo("section", "sessions/runners")}">${d.runners ?? 0} runners on Sessions</a>, ` +
  `skill spend on <a href="${hrefTo("cost_by", "skill")}">Costs, Spend by skill</a>`) : "");

const stackCell = (v, cls = "") => `<td class="${cls}">${v == null || v === "" ? "-" : esc(String(v))}</td>`;

// One table's rows under its head, the page the server sent (layout::page_rows; the shared table
// draws the pager), or the words for none: `none` when nothing is there at all, `miss` when the
// view hides every row.
function stackList(title, part, cols, row, miss, none) {
  const t = part.table, rows = part.rows || [];
  return secHead("", title, tblCount(t)) + (rows.length
    ? tblPanel(tblHead(t, cols), rows.map(row), "sched")
    : `<div class="panel">${t.total ? miss : none}</div>`);
}

// The skills' list names the window its calls column counts and the drift snapshot's day.
// A link to one skill (`q=skill:=<name>`) opens that row once, so its backlinks show on arrival; a
// click that shuts it keeps it shut until the query changes.
let linkedQuery = null;
function skillsBody(d) {
  const q = new URLSearchParams(st.views.stack || "").get("q") || "";
  if (q.startsWith("skill:=") && d.rows?.length === 1 && linkedQuery !== q) { linkedQuery = q; stk.sel = d.rows[0].name; }
  const days = d.use_days ? `calls over the newest ${d.use_days} day snapshots` : `calls ${NOT_READ}`;
  const drift = d.drift_day ? `drift as of ${d.drift_day}` : `drift ${NOT_READ}`;
  return `<div class="muted">${esc(days)}; ${esc(drift)}</div>` +
    stackList("Skills", d, SKILL_COLS, skillRow, "No skills match.", "No skills are installed.");
}

function skillRow(r) {
  const open = r.name === stk.sel;
  const runners = (r.runners || []).map((n) => `<a href="${hrefTo("runner", n)}">${esc(n)}</a>`).join(", ") || "-";
  const drift = [...new Set((r.drift || []).map((f) => f.kind))];
  const row = `<tr class="jr${open ? " sel" : ""}" data-key="${esc(r.name)}">` +
    `<td class="wrap">${esc(r.name)}${r.paths?.length ? ` <span class="muted" title="listed only once a session touches ${esc(r.paths.join(", "))}">scoped</span>` : ""}</td>` +
    stackCell(r.category, "muted") + stackCell(r.repo, "muted") + stackCell(r.calls, "n") + `<td class="wrap">${runners}</td>` +
    stackCell(drift.join(", "), drift.length ? "warn" : "") + `</tr>`;
  return open ? row + skillDetail(r) : row;
}

function skillDetail(r) {
  const finds = (r.drift || []).map((f) => `<div><span class="warn">${esc(f.kind)}</span> ${esc(f.item)} <span class="muted">${esc(f.detail)}</span></div>`).join("");
  const ran = (r.ran || []).map((x) => `<div><a href="${esc(x.link)}">${esc(shownFull(x.title) || x.session_id.slice(0, 8))}</a> <span class="muted">${esc(x.project)}, ${x.calls} call${x.calls === 1 ? "" : "s"}, ${esc(x.updated)}</span></div>`).join("");
  return `<tr class="wdet"><td colspan="${Object.keys(SKILL_COLS).length}"><div class="sdet">` +
    `<div>${esc(r.description || "no description")}</div>` +
    kvLine("Loads on", esc((r.paths || []).join(", "))) + kvLine("Drift", finds) + kvLine("Ran in", ran) +
    kvLine("Spend", `<a href="${hrefTo("skill_cost", r.name)}">Costs, Spend by skill</a>`) + `</div></td></tr>`;
}

// Flows: ARCHITECTURE.md's Flows table. A row opens its doc section, read now from the file the
// row names, with its picture; `flowDocs` keeps each opened section until the next read.
const flowDocs = {};
let flowOpen = null;
function flowRow(r) {
  const open = r.flow === flowOpen;
  const row = `<tr class="jf${open ? " sel" : ""}" data-flow="${esc(r.flow)}" title="${esc((r.why || []).join("; "))}">${stackCell(r.flow)}${stackCell(r.question, "wrap muted")}` +
    `${stackCell((r.source || "").replace(/^~\//, ""), "wrap muted")}${stackCell((r.picture || "").split("/").pop(), "muted")}` +
    `${stackCell((r.checked || []).map((t) => t.split("/").pop()).join(", ") || "none", r.checked?.length ? "muted" : "warn")}${stackCell(r.state, levelClass(r.level))}</tr>`;
  return open ? row + flowDetail(r) : row;
}
// An opened flow: the head reads the row the table shows (name, state, question, then the
// name/value facts); the doc section below keeps its own subheadings but not the doc's heading
// for the flow, which hub_core::stack::flow_section drops. A broken flow's `why` lines are error panels.
function flowHead(r) {
  // The picture is a fact only while the server has not said there is none to draw (a missing or non-svg file).
  const picture = flowDocs[r.flow]?.picture === false ? "" : (r.picture || "").split("/").pop();
  const checked = (r.checked || []).map((t) => t.split("/").pop()).join(", ") || "none";
  return `<div class="fhead"><div class="ftitle">${secHead("", r.flow, null, r.level, "h3")}${statePill(r.state, r.level)}</div>` +
    (r.question ? `<div class="muted fq">${esc(r.question)}</div>` : "") +
    facts([["Defined in", (r.source || "").replace(/^~\//, "")], ["Checked by", checked], ["Picture", picture]]) + `</div>`;
}
function flowDetail(r) {
  const d = flowDocs[r.flow], why = (r.why || []).map((w) => errPanel(w)).join("");
  const body = !d ? `<div class="muted">Reading ${esc(r.source)}...</div>` : d.err ? `<div class="panel down">${esc(d.err)}</div>`
    : `<div class="md">${md(d.text)}</div>${d.picture ? `<img class="flowpic" alt="${esc(r.flow)}" src="/api/stack/flow.svg?name=${encodeURIComponent(r.flow)}">` : ""}`;
  return `<tr class="wdet"><td colspan="${Object.keys(FLOW_COLS).length}"><div class="sdet flowdoc">${flowHead(r)}${why}${body}</div></td></tr>`;
}
async function flowLoad(name) {
  try { flowDocs[name] = await api(`/api/stack/flow?name=${encodeURIComponent(name)}`); }
  catch (e) { flowDocs[name] = { err: e.message }; }
  stk.render();
}
const flowsBody = (d) => `<div class="muted">From the Flows table of ARCHITECTURE.md; checked by a test that fails when the code leaves the doc.</div>` +
  stackList("Flows", d.flows, FLOW_COLS, flowRow, "No flows match.", "ARCHITECTURE.md lists no flows.");

const agentRow = (r) => `<tr title="${esc(r.description)}"><td>${esc(r.name)}</td>${stackCell(r.model || "inherit", r.model ? "" : "muted")}` +
  `${stackCell(r.tools, "wrap muted")}${stackCell(r.repo, "muted")}</tr>`;
const agentsBody = (d) => stackList("Subagents", d.agents, AGENT_COLS, agentRow, "No subagents match.", "No subagents are defined.");

const hookRow = (r) => `<tr title="${esc(r.command)}">${stackCell(r.harness, "muted")}${stackCell(r.event)}${stackCell(r.matcher || "*", "wrap muted")}` +
  `<td class="${r.found ? "" : "bad"}">${esc(r.script)}${r.found ? "" : " (missing)"}</td>${stackCell(r.from, "muted")}${hookRules(r)}</tr>`;
// A hook's mechanism rows in the ledger, linked to Rules filtered to exactly their source.
const hookRules = (r) => r.rules
  ? `<td class="n"><a href="${hrefTo("source_rules", r.source)}" title="its rows in the rules ledger">${r.rules}</a></td>`
  : stackCell("-", "n muted");
const hooksBody = (d) => stackList("Hooks", d.hooks, HOOK_COLS, hookRow, "No hooks match.", "No hooks are configured.");

const ruleRow = (r) => `<tr title="${esc(r.why || r.today)}">${stackCell(r.rule, "wrap")}${stackCell(r.kind, "muted")}${stackCell(r.number, "wrap")}` +
  `${stackCell(r.confidence, "muted")}${stackCell(r.state, levelClass(r.level))}${stackCell(r.source, "wrap muted")}</tr>`;

const rulesBody = (d) => stackList("Rules", d.rules, RULE_COLS, ruleRow, "No rules match.", "No rules are recorded.");

// Under the rules and their pager: the path-scoped rule files and the globs that load each.
function ruleFiles(d) {
  const files = (d?.rule_files || []).map((f) => `<div><b>${esc(f.name)}</b> <span class="muted">${esc((f.paths || []).join(", "))}</span></div>`).join("");
  return files ? `<div class="panel"><div class="muted">Path-scoped rules (.claude/rules)</div>${files}</div>` : "";
}

$("stack").addEventListener("click", (e) => {
  const t = e.target;
  if (t.closest("a") || t.closest("details") || t.closest("button")) return;
  const fr = t.closest("tr.jf");
  if (fr && stk.data) {
    const name = fr.dataset.flow;
    flowOpen = flowOpen === name ? null : name;
    if (flowOpen) { delete flowDocs[name]; flowLoad(name); }
    stk.render();
    return;
  }
  const tr = t.closest("tr.jr");
  if (!tr || !stk.data) return;
  stk.sel = stk.sel === tr.dataset.key ? null : tr.dataset.key;
  stk.render();
});

const pollStack = poll("stack", stk.refresh, STACK_REFRESH_MS);
TABS.stack = {
  show() { stk.render(); pollStack(); },
  onEvent(ev) { if (ev.kind === "resync" && st.tab === "stack") stk.refresh(); },
};
