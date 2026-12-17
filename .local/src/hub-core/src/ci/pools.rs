//! The runner pools and the runners in them, as the CI board reads them from the infra snapshot.

use super::*;

/// The scale set an ARC runner's name says, `<scale set>-runner-<id>` split as `jobpods::kind_of`
/// splits its pod's owner, when that is a scale set the exporter reports. None for a fixed slot.
pub(super) fn arc_set(pools: &[Pool], runner: &str) -> Option<String> {
    let set = crate::jobpods::kind_of("EphemeralRunner", runner, runner);
    pools.iter().any(|p| p.name == set).then_some(set)
}

/// An ephemeral pool's runner GitHub still lists after its job pod is gone (finished, deleted):
/// the exporter files it under a host that is no machine (`unknown`, `arc-org`), it runs nothing
/// and sits on no node, so it has no row, no slot and takes no job (2026-11-27: 6 rows with host
/// unknown, 3 of them with no job). Read only when the job pods were read at all, an idle
/// cluster with no pod included.
pub(super) fn gone(infra: &Infra, pools: &[Pool], name: &str) -> bool {
    infra.instant.contains_key("job_pods")
        && infra.pod(name).is_none()
        && pools
            .iter()
            .any(|p| !p.name.is_empty() && name.starts_with(p.name))
}

/// The names of the runners `gone` says have no pod, for the machine rows.
pub fn gone_runners(infra: &Infra) -> HashSet<String> {
    let pools = pools(infra);
    infra
        .get("runners")
        .iter()
        .map(|s| s.label("name"))
        .filter(|n| gone(infra, &pools, n))
        .map(String::from)
        .collect()
}

/// A runner as the exporter reports it, one per name.
pub(super) struct Runner<'a> {
    pub(super) s: &'a Series,
    /// Its machine's one name (`Infra::aliases`): the runner label can be the node's hostname.
    pub(super) host: String,
    pub(super) labels: Vec<String>,
    /// The kind of job it runs while busy (`Infra::job_kinds`). Its runner row has no pool: an
    /// agnostic slot takes every kind, so only `ci_runner_job` says which one it runs.
    pub(super) kind: Option<&'a str>,
}

pub(super) fn lower(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect()
}

pub(super) fn holds(have: &[String], need: &[String]) -> bool {
    need.iter().all(|x| have.contains(x))
}

/// An ephemeral runner pool, the exporter's `ci_runner_pool` row: an ARC scale set or the KEDA
/// forgejo-runner job.
pub(super) struct Pool<'a> {
    pub(super) name: &'a str,
    pub(super) forge: &'a str,
    /// `org` (every repo of its owner), or the `owner/repo` of a repo-scoped scale set.
    pub(super) scope: &'a str,
    pub(super) labels: Vec<String>,
}

impl Pool<'_> {
    /// Whether it may take a job of this forge (empty reads github, on either side) in this
    /// repo of this owner. A repo-scoped pool matches the repo's owner and name; with no owner
    /// known (a waiting row with no URL) it matches by the short name alone.
    ///
    /// An org-scoped set holds the runners of an organisation, and the pool row names no
    /// organisation. A personal account has none: its repos each get a scale set of their own
    /// (`owned`: the owner has a repo-scoped pool), so an org set never takes its jobs
    /// (2026-11-27: `arc-org-light` was named for `.dotfiles` jobs it cannot take).
    pub(super) fn serves(&self, forge: &str, owner: &str, repo: &str, owned: bool) -> bool {
        if github(self.forge) != github(forge) {
            return false;
        }
        if self.scope == "org" {
            return !owned;
        }
        let (own, name) = self.scope.split_once('/').unwrap_or(("", self.scope));
        name.eq_ignore_ascii_case(repo) && (owner.is_empty() || own.eq_ignore_ascii_case(owner))
    }
}

pub(super) fn github(f: &str) -> &str {
    if f.is_empty() {
        "github"
    } else {
        f
    }
}

/// The pools that may take a job of this forge in this repo of this owner.
pub(super) fn serving<'p>(
    pools: &'p [Pool<'p>],
    forge: &str,
    owner: &str,
    repo: &str,
) -> Vec<&'p Pool<'p>> {
    let owned = !owner.is_empty()
        && pools.iter().any(|p| {
            github(p.forge) == github(forge)
                && p.scope
                    .split_once('/')
                    .is_some_and(|(o, _)| o.eq_ignore_ascii_case(owner))
        });
    pools
        .iter()
        .filter(|p| p.serves(forge, owner, repo, owned))
        .collect()
}

/// The owner in a job's URL (`https://github.com/<owner>/<repo>/actions/...`), else empty.
pub(super) fn owner_of(url: &str) -> &str {
    url.split_once("://")
        .and_then(|(_, rest)| rest.split('/').nth(1))
        .unwrap_or_default()
}

pub(super) fn pools(infra: &Infra) -> Vec<Pool<'_>> {
    infra
        .get("pools")
        .iter()
        .map(|s| Pool {
            name: s.label("name"),
            forge: s.label("forge"),
            scope: s.label("scope"),
            labels: lower(s.label("labels")),
        })
        .collect()
}

/// One row per runner name, a running one winning when two exporter pods disagree during a
/// rollout.
pub(super) fn runners(infra: &Infra) -> Vec<Runner<'_>> {
    let alias = infra.aliases();
    let kinds = infra.job_kinds();
    let pools = pools(infra);
    let mut by: BTreeMap<&str, &Series> = BTreeMap::new();
    for s in infra.get("runners") {
        if gone(infra, &pools, s.label("name")) {
            continue;
        }
        let e = by.entry(s.label("name")).or_insert(s);
        if s.label("state") == "running" && e.label("state") != "running" {
            *e = s;
        }
    }
    by.into_iter()
        .map(|(n, s)| Runner {
            s,
            host: infra.runner_host(&alias, s),
            labels: lower(s.label("labels")),
            kind: kinds.get(n).copied(),
        })
        .collect()
}

/// A runner's state now, as every CI table says it: `busy`, `idle` or `off`; an offline runner
/// is down (`Infra::runners_down`).
pub(super) fn now_of(r: &Runner) -> &'static str {
    match r.s.label("state") {
        "running" => "busy",
        "idle" => "idle",
        _ => "off",
    }
}

/// One runner on its machine now, once per name: what a machine page's slots list.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct RunnerNow {
    #[serde(rename = "name")]
    pub runner: String,
    /// Its machine's one name (`Infra::aliases`).
    pub host: String,
    /// As `now_of` says it.
    pub state: String,
    /// The job it runs (`repo / job`), else empty.
    pub job: String,
}

/// Every runner now, by name.
pub fn runners_now(infra: &Infra) -> Vec<RunnerNow> {
    runners(infra)
        .iter()
        .map(|r| {
            let state = now_of(r);
            let job = match (state, r.s.label("repo")) {
                ("busy", "") => job_name(r.s),
                ("busy", repo) => format!("{repo} / {}", job_name(r.s)),
                _ => String::new(),
            };
            RunnerNow {
                runner: r.s.label("name").into(),
                host: r.host.clone(),
                state: state.into(),
                job,
            }
        })
        .collect()
}
