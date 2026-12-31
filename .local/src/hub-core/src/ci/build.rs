//! The runners board (`Ci`) from the runner series: a row per busy runner and local gate, then the
//! queue, the counts and the red lines.

use super::*;

/// A runner's slot number: the digits after its last `-` or `/`, else its name less the host.
pub(super) fn slot_of(name: &str, host: &str) -> String {
    let tail = name.rsplit(['-', '/']).next().unwrap_or(name);
    if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
        tail.to_string()
    } else {
        name.strip_prefix(host)
            .map(|s| s.trim_start_matches('-'))
            .filter(|s| !s.is_empty())
            .unwrap_or(name)
            .to_string()
    }
}

/// The usual job time per (pool, workflow) from the exporter's day of finished jobs, as
/// (median, p90).
pub(super) fn usual(infra: &Infra) -> HashMap<(String, String), (i64, Option<i64>)> {
    let mut by: HashMap<(String, String), (Option<i64>, Option<i64>)> = HashMap::new();
    for s in infra.get("job_usual") {
        let Some(v) = s.value.map(|v| v as i64) else {
            continue;
        };
        let e = by
            .entry((s.label("pool").into(), s.label("workflow").into()))
            .or_default();
        match s.label("quantile") {
            "0.5" => e.0 = Some(v),
            "0.9" => e.1 = Some(v),
            _ => {}
        }
    }
    by.into_iter()
        .filter_map(|(k, (m, p))| Some((k, (m?, p))))
        .collect()
}

/// A busy runner's usual job time: its job's kind and workflow in `usual`, none while the kind is
/// not known.
pub(super) fn usual_of(
    usual: &HashMap<(String, String), (i64, Option<i64>)>,
    r: &Runner,
) -> Option<(i64, Option<i64>)> {
    usual
        .get(&(r.kind?.into(), r.s.label("workflow").into()))
        .copied()
}

pub(super) fn job_name(s: &Series) -> String {
    ["job_name", "workflow"]
        .into_iter()
        .map(|k| s.label(k))
        .find(|v| !v.is_empty())
        .unwrap_or("-")
        .to_string()
}

pub fn build(infra: &Infra) -> Ci {
    let all = runners(infra);
    let mut ci = Ci::default();
    let (mut hosts, mut rows) = runner_rows(infra, &all);
    local_gate_rows(infra, &mut hosts, &mut rows);
    // Busy hosts first, then by name; on a host the longest job first.
    let busy_on = |h: &str| {
        rows.iter()
            .filter(|r| r.host == h && r.state == "busy")
            .count()
    };
    let host_rank: HashMap<String, usize> = hosts.iter().map(|h| (h.clone(), busy_on(h))).collect();
    rows.sort_by(|a, b| {
        host_rank[&b.host]
            .cmp(&host_rank[&a.host])
            .then_with(|| a.host.cmp(&b.host))
            .then_with(|| a.pool.cmp(&b.pool))
            .then_with(|| b.ran.cmp(&a.ran))
            .then_with(|| a.slot.cmp(&b.slot))
    });
    for (b, s) in slots_by_host(infra).into_values() {
        ci.busy += b;
        ci.slots += s;
    }
    ci.hosts = hosts.len() as u32;
    ci.rows = rows;
    ci.queue = queue(infra, &all);
    ci.queued = ci.queue.iter().map(|q| q.n).sum();
    ci.oldest = ci.queue.iter().map(|q| q.wait).max().unwrap_or(0);
    ci.red = Shown::notes(ci.red_lines());
    ci.day = day(infra, crate::text::local_day_start(infra.at as i64));
    ci
}

fn runner_rows(infra: &Infra, all: &[Runner]) -> (BTreeSet<String>, Vec<Slot>) {
    let sets = pools(infra);
    let usual = usual(infra);
    let mut hosts: BTreeSet<String> = BTreeSet::new();
    let mut rows: Vec<Slot> = vec![];
    for r in all {
        let s = r.s;
        let host = r.host.clone();
        hosts.insert(host.clone());
        // A runner with no job has no row: the machine rows say what is booked.
        if now_of(r) != "busy" {
            continue;
        }
        let ran = s.value.map(|v| v as i64).filter(|v| *v > 0);
        let u = usual_of(&usual, r);
        let title = s.label("title");
        let pod = infra.pod(s.label("name"));
        rows.push(Slot {
            host,
            slot: slot_of(s.label("name"), s.label("host")),
            pool: r.kind.unwrap_or_default().into(),
            state: "busy".into(),
            job: job_name(s),
            repo: s.label("repo").into(),
            pr: s.label("pr").into(),
            branch: if !title.is_empty() && title != s.label("workflow") {
                title.into()
            } else {
                s.label("branch").into()
            },
            ran,
            usual: u.map(|u| u.0),
            late: ran
                .is_some_and(|t| t > LONG_RUN_SECS || u.and_then(|u| u.1).is_some_and(|p| t > p)),
            pod: pod.is_some(),
            set: pod
                .map(|p| p.kind.clone())
                .or_else(|| arc_set(&sets, s.label("name")))
                .unwrap_or_default(),
        });
    }
    (hosts, rows)
}

fn local_gate_rows(infra: &Infra, hosts: &mut BTreeSet<String>, rows: &mut Vec<Slot>) {
    let alias = infra.aliases();
    // A machine that is not a runner runs its gates locally: one busy row each, no slot number.
    for g in infra.get("gates") {
        let host = crate::infra::host(&alias, g.label("host"));
        hosts.insert(host.clone());
        let repo = match g.label("repo") {
            "" => g.label("worktree"),
            r => r,
        };
        let branch = g.label("branch");
        let pr = infra
            .get("runners")
            .iter()
            .chain(infra.get("waiting"))
            .find(|s| {
                s.label("repo") == repo && s.label("branch") == branch && !s.label("pr").is_empty()
            })
            .map_or("", |s| s.label("pr"));
        let ran = g.value.map(|v| v as i64).filter(|v| *v > 0);
        rows.push(Slot {
            host,
            slot: "-".into(),
            pool: crate::machines::LOCAL_POOL.into(),
            state: "busy".into(),
            job: format!("{} (local)", g.label("platform")),
            repo: repo.into(),
            pr: pr.into(),
            branch: branch.into(),
            ran,
            late: ran.is_some_and(|t| t > LONG_RUN_SECS),
            ..Default::default()
        });
    }
}
