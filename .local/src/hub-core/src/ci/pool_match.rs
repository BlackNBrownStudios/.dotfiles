//! Which runner pools could take a waiting job, and why the others do not.

use super::*;

/// The slots in one pool that can take the jobs it has long waited on.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct PoolMatch {
    pub pool: String,
    /// Runners running or idle, each once.
    pub slots: u32,
    pub busy: u32,
    /// Runners in any state: no slot because they are down reads differently from no runner
    /// with the labels.
    pub runners: u32,
    /// `<pool>/<label set> | <label set>`, each set sorted, as fleet-bench's finding names it.
    pub labels: String,
    /// The scale sets holding those labels and their pods (`ScalePods`).
    pub scale: ScalePods,
}

/// The ephemeral pools (ARC scale sets) holding a pool's labels, each once. Their runners are
/// pods, not registered runners, so `slots` and `runners` read 0 for them while pods run.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct ScalePods {
    pub sets: Vec<String>,
    /// Those sets' job pods a node has taken, running or starting; None while the cluster's pods
    /// are unread.
    pub pods: Option<u32>,
    /// Those sets' job pods the scheduler has found no room: node cpu, memory or a Unity tree.
    pub pending: Option<u32>,
}

fn scale_pods(infra: &Infra, pools: &[Pool], sets: &BTreeSet<Vec<String>>) -> ScalePods {
    let sets: Vec<String> = pools
        .iter()
        .filter(|p| sets.iter().any(|set| holds(&p.labels, set)))
        .map(|p| p.name.to_string())
        .collect();
    let read = infra.pods_unread().is_none() && infra.instant.contains_key("job_pods");
    let count = |f: fn(&crate::jobpods::JobPod) -> bool| {
        read.then(|| {
            let mine = infra
                .pods
                .iter()
                .filter(|p| !p.reserved && sets.contains(&p.kind));
            mine.filter(|p| f(p)).count() as u32
        })
    };
    ScalePods {
        pods: count(|p| !p.node.is_empty()),
        pending: count(|p| p.node.is_empty()),
        sets,
    }
}

/// `<pool>/<label set> | <label set>`, each set sorted, as fleet-bench's finding names it.
fn labels_of(pool: &str, sets: &BTreeSet<Vec<String>>) -> String {
    let sets: Vec<String> = sets.iter().map(|s| s.join(",")).collect();
    format!("{pool}/{}", sets.join(" | "))
}

/// Per pool, the runners that can take the jobs waiting `min_wait` seconds or longer: a pool's
/// total busy/slots says nothing about a job that fits two of its ten runners (2026-11-05:
/// razer-laptop-unity-pool-1/2 were the only ones that matched while mac-studio slots sat idle).
/// Nothing when no job waits that long, or no runner is read: the finding then falls back to the
/// pool's own totals. A job an ephemeral pool of its own holds is left out: its labels match.
pub fn pool_match(infra: &Infra, min_wait: i64) -> Vec<PoolMatch> {
    let all = runners(infra);
    if all.is_empty() {
        return vec![];
    }
    let pools = pools(infra);
    let mut sets: BTreeMap<String, BTreeSet<Vec<String>>> = BTreeMap::new();
    for s in infra.get("waiting") {
        let mut labels = lower(s.label("labels"));
        labels.sort();
        if s.label("stuck") != "true"
            && s.value.is_some_and(|v| v as i64 >= min_wait)
            && !s.label("pool").is_empty()
            && s.label("hosted") != "true"
            && !labels.is_empty()
            && !serving(
                &pools,
                s.label("forge"),
                owner_of(s.label("url")),
                s.label("repo"),
            )
            .iter()
            .any(|p| holds(&p.labels, &labels))
        {
            sets.entry(s.label("pool").into())
                .or_default()
                .insert(labels);
        }
    }
    sets.into_iter()
        .map(|(pool, sets)| {
            let fit: Vec<&Runner> = all
                .iter()
                .filter(|r| sets.iter().any(|set| holds(&r.labels, set)))
                .collect();
            let slot = |r: &&&Runner| matches!(r.s.label("state"), "running" | "idle");
            PoolMatch {
                slots: fit.iter().filter(slot).count() as u32,
                busy: fit
                    .iter()
                    .filter(|r| r.s.label("state") == "running")
                    .count() as u32,
                runners: fit.len() as u32,
                labels: labels_of(&pool, &sets),
                scale: scale_pods(infra, &pools, &sets),
                pool,
            }
        })
        .collect()
}

/// `pool_match` as the tab-separated rows fleet-bench reads: metric, label, value. A pool whose
/// matching labels an ephemeral pool holds adds `cc:pool_match_pods`, `cc:pool_match_pending` and
/// `cc:pool_match_sets` (`<pool>/<set> | <set>`), since its runners are pods the other rows do not count.
pub fn pool_match_rows(infra: &Infra, min_wait: i64) -> String {
    pool_match(infra, min_wait)
        .iter()
        .flat_map(|m| {
            let mut rows = vec![
                format!("cc:pool_match_slots\t{}\t{}", m.pool, m.slots),
                format!("cc:pool_match_busy\t{}\t{}", m.pool, m.busy),
                format!("cc:pool_match_runners\t{}\t{}", m.pool, m.runners),
                format!("cc:pool_match_labels\t{}\t1", m.labels),
            ];
            let sc = &m.scale;
            if let (false, Some(pods), Some(pending)) = (sc.sets.is_empty(), sc.pods, sc.pending) {
                rows.extend([
                    format!("cc:pool_match_pods\t{}\t{pods}", m.pool),
                    format!("cc:pool_match_pending\t{}\t{pending}", m.pool),
                    format!("cc:pool_match_sets\t{}/{}\t1", m.pool, sc.sets.join(" | ")),
                ]);
            }
            rows
        })
        .map(|l| l + "\n")
        .collect()
}
