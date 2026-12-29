"use strict";
// A project's changelog (`release-state changelog`, /api/releases/changelog) as an app's Releases
// page and a project's Changelog tab both draw it. Each page keeps its own state
// { project, tag, data, err }: `tag` "" is the newest, `data` the last answer, up until the next.
const clPath = (project, tag) => `/api/releases/changelog?project=${encodeURIComponent(project)}${tag ? "&tag=" + encodeURIComponent(tag) : ""}`;
function clOpen(c, project, tag = "") {
  if (c.project !== project) Object.assign(c, { data: null, err: null });
  Object.assign(c, { project, tag });
}

// What the tag shipped, with every tag of the project to pick from, newest first. `path` is the
// page's read now. A refused pick keeps the picker, so another tag can be tried.
function clHtml(c, path) {
  const d = c.data, loading = !!(path && queryPeek(path)?.fetching);
  const warn = c.err ? `<span class="warn">${esc(c.err)}</span>` : "";
  if (!d) return warn || `<span class="muted">reading...</span>`;
  const opts = d.tags.map((t) => `<option${t === d.tag ? " selected" : ""}>${esc(t)}</option>`).join("");
  const says = warn || `<span class="muted">${esc(d.range)}, from ${esc(d.source)}${loading ? ", reading..." : ""}</span>`;
  const text = c.err ? "" : d.text ? `<div class="md rel-cl">${md(d.text)}</div>` : `<div class="muted">No merged PRs in ${esc(d.range)}.</div>`;
  return `<select class="rel-tag" aria-label="Changelog tag" data-project="${esc(c.project)}">${opts}</select> ${says}${text}`;
}
