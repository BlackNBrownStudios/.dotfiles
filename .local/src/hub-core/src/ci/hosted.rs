//! GitHub's own runners on the CI glance: machine `HOSTED`, which no runner row of ours holds.

use super::*;

/// What runs on machine `host`, taken from `work` (`work_by_host`); for `HOSTED`, GitHub's own
/// runners' jobs by repo, the most first (`hosted`), so its row says what runs there.
pub(super) fn work_of(
    work: &mut BTreeMap<String, Vec<Work>>,
    infra: &Infra,
    host: &str,
) -> Vec<Work> {
    match work.remove(host) {
        Some(w) => w,
        None if host == HOSTED => hosted(infra)
            .into_iter()
            .map(|h| Work {
                set: HOSTED.into(),
                repo: h.repo,
                n: h.n,
                ..Default::default()
            })
            .collect(),
        None => Vec::new(),
    }
}
