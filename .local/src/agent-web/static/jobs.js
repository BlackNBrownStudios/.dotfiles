"use strict";
// Infra's Jobs section: every job that runs on its own (agentctl runners, user timers, Unity gates,
// k8s CronJobs; CI runs are one count line linking to Infra's CI runs), from /api/jobs, and one run's log from /api/jobs/log. The table is the
// shared one (table.js): the server filters and sorts by the view in Infra's URL query, and
// describes the section; this file draws it through page.js and opens a row's log.

// Most sources are files and journald, which push nothing to a browser, so Infra's read
// (infra.js) re-reads it on the board's cadence while Jobs is open; the server folds reads inside 15s into one.
// `#infra/jobs/<name>` (hub_core::links Kind::Job) lists every run of that one job instead of the
// folded list; `hist` is the name the rows on hand were read for.
const jobName = () => pageId("infra", "jobs");
// The Jobs section hub-core describes (hub_core::jobs::page::jobs_page, in `page`): its head and
// the lines before the table (a job's history, CI, what it could not read, when it was read), then
// the table. A body that could not be read at all carries only `errors`.
const jobsSplit = (d) => viewSplit(d, "jobs");
const jst = tblTab({
  tab: "infra", id: "jobs", api: "/api/jobs", get hint() { return jobsSplit(jst.data).table?.hint || ""; },
  state: { hist: "", log: null },
  params: (p) => { if (jobName()) p.set("name", jobName()); },
  table: (t) => { const m = jobsSplit(t.data).table; return m && viewSummary(m); },
  head: (t) => jobsHead(t.data), body: (t) => jobsBody(t.data), tail: () => jobsTail(),
});

function jobsHead(d) {
  const sec = (d?.page || []).find((x) => x.id === "jobs");
  return sec ? viewSection({ ...sec, parts: jobsSplit(d).lead }) : errPanels(d?.errors);
}

// The open row keeps the selected highlight the shared row draws as kind "sel".
function jobsBody(d) {
  const m = jobsSplit(d).table;
  return m ? viewRows({ ...m, rows: m.rows.map((r) => (r.key === jst.sel ? { ...r, kind: "sel" } : r)) }) : "";
}

const jobsTail = () => viewParts(jobsSplit(jst.data).rest) +
  (jst.log ? `${secHead("", "Log")}<div class="panel">${pageRow("Job", esc(jst.log.title))}<pre class="joblog">${esc(jst.log.text)}</pre></div>` : "");

// A job's log through /api/jobs/log (its byte range for an agentctl run), or why it has none.
// A runner's page (Sessions, Runners) reads its runs' logs here too.
async function jobLogText(j) {
  if (!j.log) return j.url ? `No log here; the job's page: ${j.url}` : "This job keeps no log.";
  try {
    return await query("/api/jobs/log?ref=" + encodeURIComponent(JSON.stringify(j.log)), { stale: 0 }) || "(empty)";
  } catch (e) {
    return NOT_READ + ": the log, " + e.message;
  }
}

// Row `n` of the read: its key, its job and its log pane's title, all from the server.
async function openLog(d, n) {
  const j = d.jobs[n];
  jst.sel = jobsSplit(d).table.rows[n].key;
  const log = jst.log = { title: d.titles[n], text: "Loading..." };
  jst.render();
  log.text = await jobLogText(j);
  if (st.tab === "infra") jst.render();
}

$("jobs").addEventListener("click", (e) => {
  const t = e.target;
  if (t.closest("a")) return;
  const row = t.closest("tr[data-key]");
  const m = row && jobsSplit(jst.data).table;
  const n = m ? m.rows.findIndex((r) => r.key === row.dataset.key) : -1;
  if (n >= 0) openLog(jst.data, n);
});

// Read and drawn by TABS.infra (infra.js): another job's page drops the rows read for the last.
function showJobs() {
  if (jobName() !== jst.hist) Object.assign(jst, { hist: jobName(), data: null, sel: null, log: null });
}
