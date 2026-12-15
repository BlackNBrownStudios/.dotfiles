//! Where a queued job could run: the runners that fit it and the starts it waits on.

use super::*;

pub(super) fn queue(infra: &Infra, all: &[Runner]) -> Vec<Queued> {
    let mut by: BTreeMap<[String; 7], (Queued, Vec<&Series>)> = BTreeMap::new();
    for s in infra.get("waiting") {
        if s.label("stuck") == "true" {
            continue;
        }
        let labels = lower(s.label("labels"));
        let wait = s.value.map_or(0, |v| v as i64);
        let group = ["workflow", "job_name"]
            .into_iter()
            .map(|k| s.label(k))
            .find(|v| !v.is_empty())
            .unwrap_or("-")
            .to_string();
        let (q, members) = by
            .entry([
                group.clone(),
                s.label("repo").into(),
                s.label("forge").into(),
                owner_of(s.label("url")).into(),
                s.label("pool").into(),
                s.label("hosted").into(),
                labels.join(","),
            ])
            .or_insert_with(|| {
                (
                    Queued {
                        job: group,
                        pool: s.label("pool").into(),
                        repo: s.label("repo").into(),
                        owner: owner_of(s.label("url")).into(),
                        forge: s.label("forge").into(),
                        hosted: s.label("hosted") == "true",
                        labels: needs_of(s.label("labels")),
                        ..Default::default()
                    },
                    vec![],
                )
            });
        q.n += 1;
        q.wait = q.wait.max(wait);
        members.push(s);
    }
    for (q, members) in by.values_mut() {
        q.runs = members
            .iter()
            .map(|s| run_of(s))
            .collect::<BTreeSet<_>>()
            .len() as u32;
        q.pr = shared(members.iter().map(|s| s.label("pr")));
        q.branch = shared(members.iter().map(|s| s.label("branch")));
    }
    let by: BTreeMap<[String; 7], Queued> = by.into_iter().map(|(k, (q, _))| (k, q)).collect();
    let online: Vec<&Runner> = all
        .iter()
        .filter(|r| matches!(r.s.label("state"), "running" | "idle"))
        .collect();
    let usual = usual(infra);
    let pools = pools(infra);
    let mut out: Vec<Queued> = by
        .into_iter()
        .map(|([.., labels], mut q)| {
            let need = lower(&labels);
            if q.hosted {
                q.at = HOSTED.into();
            } else if !need.is_empty() {
                q.can = fits(all, &serving(&pools, &q.forge, &q.owner, &q.repo), &need);
                (q.at, q.starts) = starts(all, &usual, &need);
                if q.at.is_empty() {
                    q.at = q.can.first().map(|f| f.host.clone()).unwrap_or_default();
                }
            }
            q
        })
        .collect();
    for q in &mut out {
        mark_stuck(q, &online, &pools);
    }
    out.sort_by(|a, b| b.wait.cmp(&a.wait).then_with(|| a.job.cmp(&b.job)));
    out
}

/// Sets `stuck` and `missing` on a queued job. GitHub's own runners are not ours to hold: a
/// hosted job waits on GitHub, stuck only when a label it asks for is none GitHub names (a quoted
/// "ubuntu-24.04", ar-8386). Any other job is stuck when no online runner holds all its labels;
/// `missing` is then the labels no online runner or pool of its own holds, empty when each is
/// held but never together.
fn mark_stuck(q: &mut Queued, online: &[&Runner], pools: &[Pool]) {
    if q.hosted {
        q.missing = q
            .labels
            .iter()
            .filter(|n| !github_label(n))
            .cloned()
            .collect();
        q.stuck = !q.missing.is_empty();
        if q.stuck {
            // No runner of GitHub's takes it, so it is nobody's: every reader of `hosted`
            // (the TUI and agent-web CAN column) then says nobody.
            q.hosted = false;
            q.at = String::new();
        }
        return;
    }
    q.stuck = q.can.is_empty() && !q.labels.is_empty();
    if q.stuck {
        let mine = serving(pools, &q.forge, &q.owner, &q.repo);
        q.missing = q
            .labels
            .iter()
            .filter(|n| {
                let n = n.to_lowercase();
                !online.iter().any(|r| r.labels.contains(&n))
                    && !mine.iter().any(|p| p.labels.contains(&n))
            })
            .cloned()
            .collect();
    }
}

/// A label GitHub's own runners can hold, as far as its spelling says: letters, digits, `.`, `-`
/// and `_`. A quote, a space or any other mark in it (the literal quotes of `"ubuntu-24.04"`) is
/// one no runner holds, so a job asking for it never starts. A well-formed name no runner holds
/// (`ubuntu-24.4`) is not caught: only the spelling is checked, so a larger runner's own name
/// stays GitHub's.
fn github_label(label: &str) -> bool {
    !label.is_empty()
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Where a job holding `need` starts first and in how many seconds: an idle fitting slot now,
/// else the busy fitting slot whose usual time less its run is least. Empty and None when no
/// fitting slot is idle or busy with a usual time.
pub(super) fn starts(
    all: &[Runner],
    usual: &HashMap<(String, String), (i64, Option<i64>)>,
    need: &[String],
) -> (String, Option<i64>) {
    let mut best: Option<(i64, &str)> = None;
    for r in all.iter().filter(|r| holds(&r.labels, need)) {
        let left = match now_of(r) {
            "idle" => 0,
            "busy" => {
                let Some((median, _)) = usual_of(usual, r) else {
                    continue;
                };
                (median - r.s.value.map_or(0, |v| v as i64)).max(0)
            }
            _ => continue,
        };
        if best.is_none_or(|(b, h)| (left, r.host.as_str()) < (b, h)) {
            best = Some((left, r.host.as_str()));
        }
    }
    best.map_or((String::new(), None), |(t, h)| (h.to_string(), Some(t)))
}

/// The hosts with an online runner holding every label (`now_of`), and the pools that may take
/// the job holding them (`pools`, state `POOL_FIT`), after an idle runner: a pool starts a pod
/// once a node has room.
pub(super) fn fits(all: &[Runner], pools: &[&Pool], need: &[String]) -> Vec<Fit> {
    let mut by: BTreeMap<&str, &str> = BTreeMap::new();
    let rank = |s: &str| {
        ["idle", POOL_FIT, "busy"]
            .iter()
            .position(|x| *x == s)
            .unwrap_or(9)
    };
    for r in all.iter().filter(|r| holds(&r.labels, need)) {
        let state = match now_of(r) {
            "off" => continue,
            s => s,
        };
        let e = by.entry(r.host.as_str()).or_insert(state);
        if rank(state) < rank(e) {
            *e = state;
        }
    }
    for p in pools.iter().filter(|p| holds(&p.labels, need)) {
        by.entry(p.name).or_insert(POOL_FIT);
    }
    let mut out: Vec<Fit> = by
        .into_iter()
        .map(|(host, state)| Fit {
            host: host.into(),
            state: state.into(),
        })
        .collect();
    out.sort_by_key(|f| (rank(&f.state), f.host.clone()));
    out
}
