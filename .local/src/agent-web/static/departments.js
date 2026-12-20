"use strict";
// Coverage, under Projects > Ladder's tables (/api/coverage: every typed project's department cells, worst first) and an
// opened product's department tabs (/api/projects/{name}/departments), both from
// hub_core::departments, the cells and words the hub TUI draws. Coverage keeps c-prefixed view
// keys because the list keeps the plain ones; a row opens its product, a cell that department.

const C_COLS = { project: ["project"], type: ["type"], stage: ["stage", "", true], product: ["product"], engineering: ["engineering"], ops: ["ops"], design: ["design"], analytics: ["analytics"], marketing: ["marketing"], legal: ["legal", "", true], support: ["support"], money: ["money", "", true] };
const cShown = () => st.tab === "projects" && !pst.open && pTab() === "ladder";

const covst = tblTab({
  tab: "projects", id: "p-cv", el: "p-cov", pre: "c", api: "/api/coverage", hint: "search, or type:game stage:beta",
  shown: cShown, wait: "Reading every product's departments (it probes their URLs)...",
  head: (t) => secHead("coverage", "Coverage", t.data.head, t.data.red ? "bad" : "") +
    errPanels((t.data.says || []).map(shownFull)),
  body: (t) => cBody(t.data),
});

function cRow(r, i, t, depts) {
  const l = tblLinks(t, i);
  return `<tr class="jr" tabindex="0" data-open="${esc(r.key)}"><td>${tblLink(l.project, r.name)}</td>` +
    `<td>${pDash(r.type)}</td><td>${pDash(r.stage)}</td>` +
    depts.map(([d]) => { const p = statePill(r.cells[d] || "off", r.tones?.[d] || "neutral"); return `<td>${l[d] ? `<a class="tl" href="${esc(l[d])}">${p}</a>` : p}</td>`; }).join("") + `</tr>`;
}

function cBody(d) {
  const t = d.table;
  const legend = t.legend ? `<div class="muted qstats">${esc(shownFull(t.legend))}</div>` : "";
  if (d.rows.length) return tblPanel(tblHead(t, C_COLS), d.rows.map((r, i) => cRow(r, i, t, d.departments))) + legend;
  return `<div class="kb-card muted">${esc(t.total ? "No product matches." : "No typed project: project-map.json gives none a type.")}</div>`;
}

// Coverage reads when it shows; what this browser kept draws while it does.
const covQ = tblReads(covst, { tab: "projects-coverage" });
const cRead = () => covQ.show();

// An opened product's tabs, by project key: {data, err} as query.js holds them (err: the last read
// failed; data, if any, is the last good one). What this browser kept draws at once, and an open
// reads them again once they are older than the stale time.
const deptGot = {};
const deptPath = (key) => `/api/projects/${encodeURIComponent(key)}/departments`;
function deptTake(key) {
  const p = queryPeek(deptPath(key));
  if (p && (p.data !== undefined || p.err)) deptGot[key] = { data: p.data, err: p.err };
}
async function deptRead(key) {
  deptTake(key);
  await query(deptPath(key), { keep: true }).catch(() => null);
  deptTake(key);
  if (st.tab === "projects" && pst.open === key) renderProjects();
}
const deptOf = (key, id) => deptGot[key]?.data?.product?.depts?.find((d) => d.id === id) || null;
// The strip's count on a department: what needs the human there, as the TUI counts it.
const deptCounts = (key) => deptGot[key]?.data?.dept_needs || {};
const deptTotal = (key) => deptGot[key]?.data?.dept_total || 0;

// The department ledger, checklist and pipelines on the shared table (projects.js P_LISTS draws them
// from /api/projects/<key>/lists/<kind>): the labels and the cell of each column the Row serves.
const D_LISTS = {
  outbound: {
    hint: "search, or state:sent channel:x", empty: "Nothing in the outbound ledger matches.",
    labels: { when: ["when"], channel: ["channel"], kind: ["kind"], item: ["item"], review: ["review"], state: ["state"], result: ["result"] },
    cells: {
      when: (i) => `<td>${when(i.sent || i.created)}</td>`,
      channel: (i) => `<td>${esc(i.channel)}</td>`,
      kind: (i) => `<td>${esc(i.kind)}</td>`,
      item: (i) => `<td class="wrap">${tblLink(i.url, shownFull(i.title))} <span class="muted">${esc(i.id)}</span></td>`,
      review: (i) => `<td>${pDash([i.verdict, i.reviewed_by].filter(Boolean).join(" by "))}</td>`,
      state: (i) => `<td>${statePill(i.state, i.state === "sent" ? "ok" : i.state === "review" ? "warn" : "neutral")}</td>`,
      result: (i) => `<td>${pDash(shownFull(i.results))}</td>`,
    },
  },
  checks: {
    hint: "search, or state:ok", empty: "No checklist item matches.",
    labels: { item: ["item"], state: ["state"], says: ["says"], evidence: ["evidence"] },
    cells: {
      item: (c) => `<td>${esc(shownFull(c.item))}</td>`,
      state: (c) => `<td>${statePill(c.state, c.level)}</td>`,
      says: (c) => `<td>${pDash(shownFull(c.says))}</td>`,
      evidence: (c) => `<td class="wrap">${/^https?:/.test(c.evidence) ? tblLink(c.evidence, c.evidence) : pDash(c.evidence)}</td>`,
    },
  },
  pipes: {
    hint: "search, or kind:x", empty: "No pipeline matches.",
    labels: { source: ["source"], kind: ["kind"], for: ["for"], last: ["last"], verdict: ["verdict"], record: ["record"] },
    cells: {
      source: (p) => `<td>${esc(p.source)}</td>`,
      kind: (p) => `<td>${esc(p.kind)}</td>`,
      for: (p) => `<td class="muted">${p.shared ? "every product" : "this one"}</td>`,
      last: (p) => `<td${p.found === "ok" ? "" : p.found === "missing" ? ` class="${p.shared ? "warn" : "bad"}"` : ` class="muted"`}>${pDash(shownFull(p.last_says))}</td>`,
      verdict: (p) => `<td>${statePill(p.verdict, p.level)}</td>`,
      record: (p) => `<td class="wrap">${pDash(p.record)}</td>`,
    },
  },
};

const D_PART = {
  "-needs": (d, sec) => secHead(sec, "Needs you", d.needs.length, d.needs[0]?.level) + (d.needs.length
    ? `<div class="kb-card">${d.needs.map((n) => `<div class="${levelClass(n.level)}">${esc(shownFull(n.says))}</div>`).join("")}</div>`
    : `<div class="kb-card muted">${d.due_at ? `Nothing; ${esc(shownFull(d.title))} is due at ${esc(d.due_at)}.` : "Nothing."}</div>`),
  "-outbound": (d, sec) => secHead(sec, "Outbound", d.outbound.length ? `${d.outbound.filter((i) => i.state === "sent").length} sent in 30d` : null) + (d.outbound.length
    ? `<div data-plist="outbound"></div>`
    : `<div class="kb-card muted">${esc(shownFull(d.outbound_says) || "Nothing in the outbound ledger: mkt draft opens an item, mkt log records a hand post.")}</div>`) +
    (shownFull(d.doctor_says) ? `<div class="muted qstats">${esc(shownFull(d.doctor_says))}</div>` : ""),
  "-checks": (d, sec) => secHead(sec, "Checklist", d.checks.length ? `${d.checks.filter((c) => c.state === "ok").length} of ${d.checks.length}` : null) + (d.checks.length
    ? `<div data-plist="checks"></div>`
    : `<div class="kb-card muted">No store file yet: game.json or mobile/metadata.yaml.</div>`),
  "-numbers": (d, sec) => secHead(sec, "Numbers", d.numbers.length || null) + `<div class="kb-card">` + (d.numbers.length
    ? d.numbers.map((n) => `<div class="cline"><b>${esc(n.metric)}</b> ${esc(shownFull(n.says))}</div>`).join("")
    : `<div class="muted">${esc(shownFull(d.numbers_says))}</div>`) +
    (d.grafana ? `<div class="cline">${tblLink(d.grafana, "trends in Grafana")}</div>` : "") + `</div>`,
  "-pipes": (d, sec) => secHead(sec, "Pipelines", d.pipes.length) + (d.pipes.length
    ? `<div data-plist="pipes"></div>`
    : `<div class="kb-card muted">No pipeline in departments.tsv feeds ${esc(shownFull(d.title))}.</div>`),
};

// A department pane: its question, then each section PROJECT_DEPTS gives it, in that order.
function deptPane(key, id) {
  const got = deptGot[key];
  if (!got) return `<div class="muted">Reading the departments...</div>`;
  if (!got.data) return errPanel(got.err, { card: true });
  const d = deptOf(key, id);
  if (!d) return `<div class="kb-card muted">${esc(got.data.says || NOT_READ)}</div>`;
  const secs = PROJECT_DEPTS.find((t) => t[0] === id)[2];
  return stalePanel(got.err) + `<div class="muted qstats">${esc(shownFull(d.question))}</div>` +
    secs.map((s) => D_PART[s.slice(s.lastIndexOf("-"))](d, s)).join("");
}
