//! GitHub's own runners on the CI glance: machine `HOSTED`, which no runner row of ours holds.

use super::*;

/// GitHub's own runners running jobs of one repo.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Hosted {
    pub repo: String,
    pub n: u32,
}

/// GitHub's own runners running jobs now, by repo, the most first: a repo's series of every kind
/// summed, one row each, and none that rounds to 0.
pub(super) fn hosted(infra: &Infra) -> Vec<Hosted> {
    let mut by: BTreeMap<String, u32> = BTreeMap::new();
    for s in infra.get("hosted") {
        *by.entry(s.label("repo").into()).or_default() +=
            s.value.unwrap_or(0.0).max(0.0).round() as u32;
    }
    let mut out: Vec<Hosted> = by
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(repo, n)| Hosted { repo, n })
        .collect();
    out.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.repo.cmp(&b.repo)));
    out
}

/// The `hosted` query failed: GitHub's own runners' jobs are unknown, never 0.
pub fn hosted_unread(infra: &Infra) -> bool {
    infra.unread.iter().any(|(q, _)| *q == "hosted")
}

/// The jobs GitHub's own runners run now, every repo's (`hosted`): the busy of their machine row
/// (`machines::hosted_machine`). None while Prometheus or that query is unread: the query keeps
/// only repos above 0, so an empty answer is 0 only once it was read.
pub fn hosted_running(infra: &Infra) -> Option<u32> {
    (infra.ok && !hosted_unread(infra)).then(|| hosted(infra).iter().map(|h| h.n).sum())
}

/// What runs on machine `host`, taken from `work` (`work_by_host`); for `HOSTED`, GitHub's own
/// runners' jobs by repo, the most first (`hosted`), with no set, since the machine is the place.
/// `HOSTED` is read from `hosted` alone, so its work always matches its busy.
pub(super) fn work_of(
    work: &mut BTreeMap<String, Vec<Work>>,
    infra: &Infra,
    host: &str,
) -> Vec<Work> {
    if host != HOSTED {
        return work.remove(host).unwrap_or_default();
    }
    hosted(infra)
        .into_iter()
        .map(|h| Work {
            repo: h.repo,
            n: h.n,
            ..Default::default()
        })
        .collect()
}
