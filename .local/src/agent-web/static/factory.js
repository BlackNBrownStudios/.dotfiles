"use strict";
// Flow's Factory inner tab (`#flow/factory`, queue.js draws it under the rail): the factory
// definition each project runs on (/api/factory, hub_core::factory). The base first, which every
// project with no file of its own runs on, then each project's file merged over it. Each card
// carries the definition's hash, the one its items are stamped with at start (`factory:`) and
// `fleet-bench models --by factory` splits by, what it changes from the base, its stages in flow
// order with their workers and routes, and its gates in landing order. Read only while the tab
// shows (dashboards rule 10, queue.js FACTORY_API); the definition's one writer is a PR to the
// private repo.

const ffac = { data: null, err: null };

function factoryTake(p) {
  if (p.data !== undefined) ffac.data = p.data;
  ffac.err = p.err;
}

// One definition: its head (who runs on it, its file and hash), then its changes, stages, gates.
function factoryCard(d) {
  const who = d.project || "Base (every project with no file of its own)";
  const head = `<div class="fhead rhead"><div class="ftitle">${secHead("", who, d.hash, "", "h3")}</div>` +
    `<div class="muted fq">${esc(d.file)}</div></div>`;
  const changes = d.project
    ? (d.changes.length
      ? tblPanel(`<tr><th data-role="lead">changes</th><th>base</th><th data-role="glance">here</th></tr>`,
        d.changes.map((c) => `<tr><td>${esc(c.path)}</td><td class="muted">${esc(c.base)}</td><td>${esc(c.value)}</td></tr>`).join(""))
      : `<div class="muted fnote">Same as the base.</div>`)
    : "";
  const stages = tblPanel(`<tr><th data-role="lead">stage</th><th data-role="glance">worker</th><th>outputs</th><th data-role="glance">next</th><th class="n">max runs</th></tr>`,
    d.stages.map((s) => `<tr><td>${esc(s.stage)}</td><td>${esc(s.worker)}</td><td>${esc(s.outputs.join(", "))}</td>` +
      `<td>${s.routes.map((r) => esc(`-> ${r.to}${r.when ? ` when ${r.when}` : ""}`)).join("<br>")}</td><td class="n">${s.max_runs ?? "-"}</td></tr>`).join(""));
  const gates = tblPanel(`<tr><th class="n">#</th><th data-role="lead">gate</th><th data-role="glance">runs when</th></tr>`,
    d.gates.map((g, i) => `<tr><td class="n">${i + 1}</td><td>${esc(g.gate)}</td><td class="${g.when ? "" : "muted"}">${esc(g.when || "always")}</td></tr>`).join(""));
  return `<div class="spanel kb-card">${head}${changes}${stages}${gates}</div>`;
}

function factoryHtml() {
  if (!ffac.data) return readPanel(ffac.err, "Reading the factory definition...");
  const d = ffac.data;
  return `<div id="sec-factory">${stalePanel(ffac.err)}${errPanels(d.errors)}${d.rows.map(factoryCard).join("")}</div>`;
}
