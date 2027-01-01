//! The steps of [`Graph::check_links`]: one reader per finding, each over the registry's targets
//! or a project's line, so the check itself only joins them.

use std::collections::{HashMap, HashSet};

use project_map::Registry;
use serde_json::{Map, Value};

use super::{
    legacy, plain_version, proof_tag, repo_key, shipped_by, Graph, LabVersion, Line, Links, Tag,
    Workflows, ROLL_GRACE_SECS,
};
use crate::builds::{Run, RunKey};
use crate::job_archive::JobArchive;
use crate::run_detail::Record;

/// Every registry tracker with its key.
pub(super) type Trackers<'r> = Vec<(&'r str, &'r Map<String, Value>)>;
/// Target id -> the project that declares it.
pub(super) type Targets<'r> = HashMap<&'r str, &'r str>;
/// (App repo's registry key, workflow path) -> the targets it deploys.
pub(super) type DeploysTo<'r> = HashMap<(String, &'r str), Vec<&'r str>>;
/// (App repo's registry key, workflow path) -> the jobs whose success is its deploy
/// (`deployJobs`), for a workflow that can run and deploy nothing.
pub(super) type DeployJobs<'r> = HashMap<(String, &'r str), Vec<&'r str>>;

/// The registry targets by id, each with its project.
pub(super) fn registry_targets<'r>(trackers: &Trackers<'r>) -> Targets<'r> {
    trackers
        .iter()
        .flat_map(|(p, t)| {
            t.get("targets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|x| x.get("id")?.as_str())
                .map(move |id| (id, *p))
        })
        .collect()
}

/// The GitHub environments with recorded Deployments whose name no registry target carries.
pub(super) fn unnamed_environments(links: &Links, targets: &Targets) -> Vec<String> {
    let mut out = vec![];
    let mut keys: Vec<&String> = links.environments.keys().collect();
    keys.sort();
    for key in keys {
        let e = &links.environments[key];
        for name in e.names.iter().filter(|n| !targets.contains_key(n.as_str())) {
            out.push(format!(
                "{}: environment {name} holds recorded Deployments and no registry target is named {name}",
                e.slug
            ));
        }
    }
    out
}

/// What the registry's `deployWorkflows` and `deployJobs` say about each app repo's workflow
/// files: the findings, which targets each declared workflow deploys, and which of its jobs do.
pub(super) fn deploy_workflows<'r>(
    reg: Option<&'r Registry>,
    links: &Links,
    targets: &Targets<'r>,
) -> (Vec<String>, DeploysTo<'r>, DeployJobs<'r>) {
    let mut out = vec![];
    let mut deploys_to: DeploysTo = HashMap::new();
    let mut deploy_jobs: DeployJobs = HashMap::new();
    for (key, w) in &links.workflows {
        if w.error.is_some() {
            continue;
        }
        let tracker = reg.and_then(|r| r.tracker(key));
        let declared = tracker
            .and_then(|t| t.get("deployWorkflows"))
            .and_then(Value::as_object);
        let files: HashSet<&str> = w.files.iter().map(|f| f.path.as_str()).collect();
        for (path, v) in declared.into_iter().flatten() {
            if !files.contains(path.as_str()) {
                out.push(format!(
                    "{key} deployWorkflows {path}: not a workflow on origin/{}",
                    w.branch
                ));
            }
            out.extend(declared_targets(key, path, v, targets, &mut deploys_to));
        }
        out.extend(unmapped_deploys(key, w, declared));
        match tracker.and_then(|t| t.get("deployJobs")) {
            None => {}
            Some(Value::Object(m)) => {
                for (path, v) in m {
                    out.extend(declared_jobs(key, path, v, &deploys_to, &mut deploy_jobs));
                }
            }
            Some(_) => out.push(format!(
                "{key} deployJobs: map each deploy workflow path to the jobs that deploy"
            )),
        }
    }
    (out, deploys_to, deploy_jobs)
}

/// One `deployJobs` entry: the job names go into `deploy_jobs` when its workflow is one
/// `deployWorkflows` maps to targets and the names are a list; otherwise it is a finding.
fn declared_jobs<'r>(
    key: &str,
    path: &'r str,
    v: &'r Value,
    deploys_to: &DeploysTo,
    deploy_jobs: &mut DeployJobs<'r>,
) -> Option<String> {
    if !deploys_to.contains_key(&(key.to_string(), path)) {
        return Some(format!(
            "{key} deployJobs {path}: not a workflow deployWorkflows maps to targets"
        ));
    }
    let names: Option<Vec<&str>> = v.as_array().filter(|a| !a.is_empty()).and_then(|a| {
        a.iter()
            .map(|n| n.as_str().filter(|n| !n.trim().is_empty()))
            .collect()
    });
    match names {
        Some(names) => {
            deploy_jobs.insert((key.to_string(), path), names);
            None
        }
        None => Some(format!(
            "{key} deployJobs {path}: give the names of the jobs that deploy, as the job archive records them"
        )),
    }
}

/// Whether the job archive's record of a run may have deployed. Only a complete record that
/// holds every one of `named` (its workflow's `deployJobs`; the archive keeps a skipped job too)
/// with none succeeded shows it deployed nothing. A missing or partial record proves nothing, and
/// a named job the record lacks is a name that does not match (a typo, a matrix job's
/// `name (leg)`), so each keeps the run counted as a deploy.
fn may_have_deployed(rec: Option<&Record>, named: &[&str]) -> bool {
    let Some(rec) = rec.filter(|r| r.complete) else {
        return true;
    };
    // A named job the record lacks, or one that succeeded: the run may have deployed.
    named.iter().any(|n| {
        let job = rec.jobs.iter().find(|j| j.job == *n);
        job.is_none_or(|j| j.result.as_deref() == Some("success"))
    })
}

/// One declared workflow's `deployWorkflows` value: the targets it names go into `deploys_to`, a
/// name that is no target or an entry with neither targets nor a reason is a finding.
fn declared_targets<'r>(
    key: &str,
    path: &'r str,
    v: &'r Value,
    targets: &Targets,
    deploys_to: &mut DeploysTo<'r>,
) -> Vec<String> {
    let mut out = vec![];
    match v {
        Value::Array(ids) => {
            for id in ids {
                match id.as_str() {
                    Some(id) if targets.contains_key(id) => deploys_to
                        .entry((key.to_string(), path))
                        .or_default()
                        .push(id),
                    _ => out.push(format!(
                        "{key} deployWorkflows {path}: {id} is no registry target"
                    )),
                }
            }
        }
        Value::String(why) if !why.trim().is_empty() => {}
        _ => out.push(format!(
            "{key} deployWorkflows {path}: give the targets it deploys, or a reason it deploys none"
        )),
    }
    out
}

/// The deploy workflows of `w` that `deployWorkflows` (`declared`) does not map.
fn unmapped_deploys(
    key: &str,
    w: &Workflows,
    declared: Option<&Map<String, Value>>,
) -> Vec<String> {
    let deploys = w.files.iter().filter(|f| f.deploy);
    deploys
        .filter(|wf| !declared.is_some_and(|d| d.contains_key(&wf.path)))
        .map(|wf| {
            format!(
                "{key} {}: a deploy workflow no registry target maps to (add it to deployWorkflows)",
                wf.path
            )
        })
        .collect()
}

/// The lab versions of project `p`, unless the collector could not read them.
fn shipped_versions<'l>(links: &'l Links, p: &str) -> Option<&'l Vec<LabVersion>> {
    links
        .versions
        .get(p)
        .filter(|v| v.error.is_none())
        .map(|v| &v.list)
}

/// A project whose tag glob matches nothing while the lab has shipped versions of it.
fn unmatched_glob(p: &str, line: &Line, versions: &[LabVersion]) -> Option<String> {
    let glob = line.glob.as_ref()?;
    (line.kind == "none" && line.error.is_none() && !versions.is_empty()).then(|| {
        format!(
            "{p}: tag glob {glob} matches no tag, and the lab has {} shipped version(s)",
            versions.len()
        )
    })
}

/// The lab versions frozen since `since` whose line has no tag, and the rows whose PR the line's
/// tags do not ship in that version. A version the roll recorded as closed uncut (`uncut`) needs
/// no tag, and its rows ship in the version they moved to or an earlier one.
fn version_findings(p: &str, line: &Line, versions: &[LabVersion], since: i64) -> Vec<String> {
    let mut out = vec![];
    let frozen = versions
        .iter()
        .filter(|v| v.rolled.is_some_and(|r| r >= since) && !legacy(&v.provenance));
    for v in frozen {
        let bare = v.version.trim_start_matches('v');
        // A stamp on a version the line did cut is stale: its rows are held to its own tag.
        let uncut = v
            .uncut
            .as_deref()
            .map(|u| u.trim_start_matches('v'))
            .filter(|_| !line.tags.iter().any(|t| t.version == bare));
        if uncut.is_none() && !line.tags.iter().any(|t| t.version == bare) {
            out.push(format!("{p} lab {}: no tag of the line", v.version));
        }
        let ships_in = uncut.unwrap_or(bare);
        for n in &v.prs {
            match line.tags.iter().find(|t| t.prs.contains(n)) {
                Some(t) if !shipped_by(&t.version, ships_in) => out.push(format!(
                    "{p} lab {}: row PR #{n} shipped in {}",
                    v.version, t.tag
                )),
                Some(_) => {}
                None => out.push(format!(
                    "{p} lab {}: row PR #{n} is in no tag of the line",
                    v.version
                )),
            }
        }
    }
    out
}

impl Graph<'_> {
    /// The successful runs of a recording deploy workflow that resolve to no release, from `from`.
    /// A run of a workflow with `deployJobs` counts only when its record in the job archive
    /// (`jobs`, read for those runs alone) shows one of them succeeded: a dispatch that only
    /// builds (submit=false, every submit job skipped) deployed nothing to resolve.
    pub(super) fn unreleased_deploys(
        &self,
        runs: &[Run],
        from: i64,
        trackers: &Trackers,
        (deploys_to, deploy_jobs): (&DeploysTo, &DeployJobs),
        jobs: Option<&JobArchive>,
    ) -> Vec<String> {
        let recording = |id: &str| self.deployed(id) == Some(&Value::Bool(true));
        let key_of: HashMap<String, &str> = trackers
            .iter()
            .filter_map(|(k, t)| Some((repo_key(t.get("github")?.as_str()?), *k)))
            .collect();
        let mut found: Vec<(&Run, Option<&Vec<&str>>)> = vec![];
        for r in runs.iter().filter(|r| {
            r.result.as_deref() == Some("success")
                && crate::fleet::ts(&r.created_at).is_some_and(|c| c >= from)
        }) {
            let Some(key) = key_of.get(&repo_key(&r.repo)) else {
                continue;
            };
            let at = (key.to_string(), r.path.as_str());
            let records = deploys_to
                .get(&at)
                .is_some_and(|ids| ids.iter().any(|id| recording(id)));
            if records && self.release(r).is_none() && !proof_tag(&r.branch) {
                found.push((r, deploy_jobs.get(&at)));
            }
        }
        let keys: Vec<RunKey> = found
            .iter()
            .filter(|(_, named)| named.is_some())
            .map(|(r, _)| r.key())
            .collect();
        let archive = jobs.map_or_else(HashMap::new, |a| crate::release_page::records(a, &keys));
        found
            .into_iter()
            .filter(|(r, named)| {
                named.is_none_or(|named| may_have_deployed(archive.get(&r.key()), named))
            })
            .map(|(r, _)| {
                format!(
                    "{} run {} ({}) deployed and resolves to no release",
                    r.repo, r.id, r.path
                )
            })
            .collect()
    }

    /// The findings of each project's line against the lab's shipped versions, held from
    /// `links.since` on.
    pub(super) fn line_findings(&self, links: &Links, now: i64) -> Vec<String> {
        let mut out = vec![];
        let mut projects: Vec<&String> = self.i.lines.keys().collect();
        projects.sort();
        for p in projects {
            let line = &self.i.lines[p];
            let Some(versions) = shipped_versions(links, p) else {
                continue;
            };
            out.extend(unmatched_glob(p, line, versions));
            if line.kind != "release" {
                continue;
            }
            out.extend(self.tag_findings(p, line, versions, links.since, now));
            out.extend(version_findings(p, line, versions, links.since));
        }
        out
    }

    /// The tags of `line` since `since` with no lab version, and their release PRs with no board row.
    fn tag_findings(
        &self,
        p: &str,
        line: &Line,
        versions: &[LabVersion],
        since: i64,
        now: i64,
    ) -> Vec<String> {
        let mut out = vec![];
        let repo = line.repo.as_deref().map(repo_key);
        let tags = line
            .tags
            .iter()
            .filter(|t| t.at.is_some_and(|a| a >= since) && !legacy(&t.provenance));
        for t in tags {
            if plain_version(&t.version)
                && t.at.is_some_and(|a| now - a >= ROLL_GRACE_SECS)
                && !versions
                    .iter()
                    .any(|v| v.version.trim_start_matches('v') == t.version)
            {
                out.push(format!("{p} {}: no lab version v{}", t.tag, t.version));
            }
            let Some(repo) = &repo else { continue };
            out.extend(self.unrowed_prs(p, t, repo, since));
        }
        out
    }

    /// The PRs of tag `t` in `repo` that landed since `since`, are no bot's, and have no board row.
    fn unrowed_prs(&self, p: &str, t: &Tag, repo: &str, since: i64) -> Vec<String> {
        let mut out = vec![];
        for n in &t.prs {
            let Some(pr) = self
                .i
                .prs
                .iter()
                .find(|x| x.number == *n && repo_key(&x.repo) == repo)
            else {
                continue;
            };
            // A PR landed before the date is history nobody recorded, never a red.
            let history = pr
                .landed_at()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .is_some_and(|t| t.timestamp() < since);
            if !history && !pr.by_bot() && self.pr_rows(repo, *n).is_empty() {
                out.push(format!("{p} {}: {repo}#{n} has no board row", t.tag));
            }
        }
        out
    }
}
