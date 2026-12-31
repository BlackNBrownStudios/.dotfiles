//! What runs on each machine: its work by scale set and job, its slots, its running jobs and the oldest
//! waiting job it can take.

use super::*;

/// The oldest waiting job a machine can take (`next_by_host`): the same label join that says
/// where a queued job starts.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Next {
    pub job: String,
    pub repo: String,
    /// Jobs waiting in the group, and the seconds its oldest has waited.
    pub n: u32,
    pub wait: i64,
}

impl Next {
    /// `Multi game (playground) 21m`: the job, its repo and how long it has waited.
    pub fn line(&self, dur: impl Fn(i64) -> String) -> String {
        let what = if self.repo.is_empty() {
            self.job.clone()
        } else {
            format!("{} ({})", self.job, self.repo)
        };
        format!("{what} {}", dur(self.wait))
    }
}

/// Jobs of one run on one machine: the same scale set, repo, PR or branch and job, a matrix's
/// shards folded (`fast tier (unit 11/24)` is `fast tier`, unit, of 24).
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Work {
    /// `Slot::set`, else the kind of job (`Slot::pool`: `unity-build`, `gates`).
    pub set: String,
    pub repo: String,
    pub pr: String,
    pub branch: String,
    pub job: String,
    /// The matrix word (`unit`, `integ`) and its shard count, when the job name carries `i/N`.
    pub unit: String,
    pub of: Option<u32>,
    /// Jobs running, the longest one's seconds, and the workflow's usual (`Slot::usual`).
    pub n: u32,
    pub ran: Option<i64>,
    pub usual: Option<i64>,
}

/// `fast tier (unit 11/24)` -> (`fast tier`, `unit`, 24); `Tests shard 2/3` -> (`Tests shard`,
/// ``, 3); a name with no `i/N` is itself.
pub(super) fn matrix(job: &str) -> (String, String, Option<u32>) {
    let inner = job.strip_suffix(')').unwrap_or(job);
    let Some((head, last)) = inner.rsplit_once(' ') else {
        return (job.into(), String::new(), None);
    };
    let of = last
        .split_once('/')
        .filter(|(i, _)| i.parse::<u32>().is_ok())
        .and_then(|(_, n)| n.parse::<u32>().ok());
    let Some(of) = of else {
        return (job.into(), String::new(), None);
    };
    match head.rsplit_once(" (").filter(|_| inner.len() < job.len()) {
        Some((base, word)) => (base.trim().into(), word.trim().into(), Some(of)),
        None => (head.trim().into(), String::new(), Some(of)),
    }
}

/// What runs on each machine, one `Work` per scale set, repo, ref and job, the most jobs first.
pub fn work_by_host<'a>(rows: impl IntoIterator<Item = &'a Slot>) -> BTreeMap<String, Vec<Work>> {
    let mut by: BTreeMap<String, Vec<Work>> = BTreeMap::new();
    for r in rows.into_iter().filter(|r| r.state == "busy") {
        // `job_name`'s "-" is a runner that names no job: no word, never a job called "-".
        let (job, unit, of) = matrix(if r.job == "-" { "" } else { &r.job });
        let set = if r.set.is_empty() { &r.pool } else { &r.set };
        let list = by.entry(r.host.clone()).or_default();
        let same = |w: &&mut Work| {
            (&w.set, &w.repo, &w.pr, &w.branch, &w.job, &w.unit, w.of)
                == (set, &r.repo, &r.pr, &r.branch, &job, &unit, of)
        };
        match list.iter_mut().find(same) {
            Some(w) => {
                w.n += 1;
                w.ran = w.ran.max(r.ran);
                w.usual = w.usual.or(r.usual);
            }
            None => list.push(Work {
                set: set.clone(),
                repo: r.repo.clone(),
                pr: r.pr.clone(),
                branch: r.branch.clone(),
                job,
                unit,
                of,
                n: 1,
                ran: r.ran,
                usual: r.usual,
            }),
        }
    }
    for list in by.values_mut() {
        list.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.repo.cmp(&b.repo)));
    }
    by
}

/// The names of the runners that report a job running (a busy runner, or one with a job kind): a
/// pod of that name has a job.
pub fn busy_runners(infra: &Infra) -> HashSet<&str> {
    let busy = infra
        .get("runners")
        .iter()
        .filter(|s| s.label("state") == "running")
        .map(|s| s.label("name"));
    let kinded = infra.get("job_kind").iter().map(|s| s.label("runner"));
    busy.chain(kinded).collect()
}

/// A job pod placed and running whose runner reports no job yet, as a `starting` row on its node,
/// so a machine's work names what books it before the job does (`jobpods::running_by_node`'s
/// `[starting]`). A Forgejo pod is none: it polls for a job and registers no runner, so it is
/// starting never, and `Glance::idle` counts it.
pub(super) fn starting(infra: &Infra) -> Vec<Slot> {
    let busy = busy_runners(infra);
    infra
        .pods
        .iter()
        .filter(|p| p.running && !p.reserved && !p.node.is_empty())
        .filter(|p| p.kind != crate::jobpods::FORGEJO_POD)
        .filter(|p| !busy.contains(p.pod.as_str()))
        .map(|p| Slot {
            host: p.node.clone(),
            set: p.kind.clone(),
            state: "busy".into(),
            job: "starting".into(),
            ..Default::default()
        })
        .collect()
}

/// Each machine's busy and slots, each physical slot once: a running runner, or an idle one. A
/// local gate is no runner, so it is no slot. An ARC runner is its job pod, no slot: `jobpods`
/// counts it on its node.
pub fn slots_by_host(infra: &Infra) -> BTreeMap<String, (u32, u32)> {
    let mut by: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for r in runners(infra) {
        if infra.pod(r.s.label("name")).is_some() {
            continue;
        }
        let e = by.entry(r.host.clone()).or_default();
        match now_of(&r) {
            "busy" => *e = (e.0 + 1, e.1 + 1),
            "idle" => e.1 += 1,
            _ => {}
        }
    }
    by
}

/// Jobs by what they are, `[kind] repo`, as lines the most first: `[unity] playground x2`.
pub fn job_lines(jobs: BTreeMap<String, u32>) -> Vec<String> {
    let mut jobs: Vec<(String, u32)> = jobs.into_iter().collect();
    jobs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    jobs.into_iter()
        .map(|(w, n)| if n > 1 { format!("{w} x{n}") } else { w })
        .collect()
}

/// The jobs running on each machine, each by kind and repo, the most of a kind first:
/// `[arc-org-light] x3, [unity] unity-core-playground`. A job pod is its scale set
/// (`jobpods::running_by_node`, by the kind of job it runs); a running fixed slot says the kind
/// of job it runs (`Slot::pool`), `job` when that is not known. Only running jobs: an idle slot
/// says nothing, and the runners table keeps each slot's state.
pub fn running_by_host(infra: &Infra) -> BTreeMap<String, Vec<String>> {
    let mut by = crate::jobpods::running_by_node(&infra.pods, &infra.job_kinds());
    for r in infra.ci.rows.iter().filter(|r| r.state == "busy" && !r.pod) {
        let kind = if r.pool.is_empty() { "job" } else { &r.pool };
        let what = if r.repo.is_empty() {
            format!("[{kind}]")
        } else {
            format!("[{kind}] {}", r.repo)
        };
        *by.entry(r.host.clone())
            .or_default()
            .entry(what)
            .or_default() += 1;
    }
    by.into_iter()
        .map(|(h, jobs)| (h, job_lines(jobs)))
        .collect()
}

/// The oldest waiting job each machine can take: the queue (oldest first) joined to the hosts
/// its labels fit (`Queued::can`, `fits`), the same subset rule GitHub uses to hand a job to a
/// runner. A job no runner can take (`stuck`) fits nowhere and is on no machine's row, and a
/// pool fit (`POOL_FIT`) is none either: keyed by the pool's name it made a machine with no
/// reading, a Health `no data` row (ar-6935, `arc-org-light`).
pub fn next_by_host(infra: &Infra) -> BTreeMap<String, Next> {
    let mut by: BTreeMap<String, Next> = BTreeMap::new();
    for q in &infra.ci.queue {
        for f in q.can.iter().filter(|f| f.state != POOL_FIT) {
            by.entry(f.host.clone()).or_insert_with(|| Next {
                job: q.job.clone(),
                repo: q.repo.clone(),
                n: q.n,
                wait: q.wait,
            });
        }
    }
    by
}
