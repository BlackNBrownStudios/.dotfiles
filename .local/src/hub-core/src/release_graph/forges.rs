//! Which PR a number means when a repo has been on two forges: each numbers its PRs from 1, so #N
//! alone names one PR per forge.

use super::{repo_key, Graph, Pr};

/// The PR a ref to `repo` means, of `same`: the PRs with its number in repos of its [`repo_key`].
/// A repo moved to another forge has one on each, and the ref's own spelling says which: the
/// store's name for the repo, else that name without its host.
fn named_pr<'p>(same: impl Iterator<Item = &'p Pr>, repo: &str) -> Option<&'p Pr> {
    same.max_by_key(|p| {
        let tail = p.repo.split_once('/').map(|(_, t)| t);
        (p.repo == repo, tail == Some(repo))
    })
}

/// PR `n` of `repo` in `prs`, by [`named_pr`].
pub fn find_pr<'p>(prs: &'p [Pr], repo: &str, n: u64) -> Option<&'p Pr> {
    let key = repo_key(repo);
    let same = prs
        .iter()
        .filter(|p| p.number == n && repo_key(&p.repo) == key);
    named_pr(same, repo)
}

impl Graph<'_> {
    /// The store's PRs numbered `n` in `repo`, one per forge.
    fn numbered(&self, repo: &str, n: u64) -> impl Iterator<Item = &Pr> {
        let at = self.pr_at.get(&(repo_key(repo), n));
        at.into_iter().flatten().map(|&i| &self.i.prs[i])
    }

    /// What the item index keys PR `n` of `repo` by: the store's own name for the repo of the PR
    /// the ref means, so a number two forges share is two PRs.
    pub(super) fn pr_id(&self, repo: &str, n: u64) -> (String, u64) {
        let pr = named_pr(self.numbered(repo, n), repo);
        (
            pr.map_or_else(|| repo_key(repo), |p| p.repo.to_lowercase()),
            n,
        )
    }

    /// The PR number `n` means in a release of commit `sha` made `at`. The line names the repo
    /// where it is now and the number is from where the PR merged, so it is the one merged as
    /// `sha` (a tag dated by its commit is a moment older than that merge), else the last one
    /// merged by `at`, else the first merged after.
    pub(super) fn shipped_pr(
        &self,
        repo: &str,
        n: u64,
        sha: Option<&str>,
        at: Option<i64>,
    ) -> Option<&Pr> {
        let Some(at) = at else {
            return named_pr(self.numbered(repo, n), repo);
        };
        self.numbered(repo, n)
            .min_by_key(|p| match p.landed_at().and_then(crate::fleet::ts) {
                Some(_) if sha.is_some() && p.merge_sha.as_deref() == sha => (0, 0),
                Some(t) => (1 + u8::from(t > at), (at - t).abs()),
                None => (3, 0),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{read_prs, Facts, Inputs, Line, Links, Tag, Versions};
    use super::*;
    use crate::queue::Item;
    use std::collections::HashMap;

    fn tag(t: &str, at: i64) -> Tag {
        Tag {
            tag: t.into(),
            version: t.trim_start_matches('v').into(),
            at: Some(at),
            ..Default::default()
        }
    }

    fn item(slug: &str, pr: &str, row: &str) -> Item {
        Item {
            slug: slug.into(),
            project: "app".into(),
            pr: Some(pr.into()),
            row_id: Some(row.into()),
            ..Default::default()
        }
    }

    /// A repo moved from GitHub to a forge that numbers its PRs from 1 again, in the store.
    fn moved_repo_prs(name: &str) -> Vec<Pr> {
        let d = std::env::temp_dir().join(format!("hub-moved-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let old = |n: u32, at: &str| {
            format!(
                r#"{{"repo":"Acme/app","number":{n},"state":"MERGED","author":"kb","updated_at":"{at}","merged_at":"{at}"}}"#
            )
        };
        let gh = [
            old(5, "2026-11-06T08:00:00Z"),
            old(6, "2026-11-20T08:00:00Z"),
        ];
        std::fs::write(d.join("Acme__app.jsonl"), gh.join("\n")).unwrap();
        std::fs::write(
            d.join("git.example.com__acme__app.jsonl"),
            [
                r#"{"repo":"git.example.com/acme/app","number":5,"state":"OPEN","author":"kb","updated_at":"2027-01-02T10:49:16Z"}"#,
                r#"{"repo":"git.example.com/acme/app","number":6,"state":"MERGED","author":"kb","updated_at":"2027-01-02T11:00:00Z","merged_at":"2027-01-02T11:00:00Z","merge_sha":"f6"}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let (prs, errors) = read_prs(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        prs
    }

    #[test]
    fn a_ref_names_the_pr_of_the_forge_it_spells() {
        let prs = moved_repo_prs("ref");
        assert_eq!(prs.len(), 4, "one PR per forge and number");
        let of = |repo: &str| find_pr(&prs, repo, 6).map(|p| p.repo.as_str());
        assert_eq!(of("Acme/app"), Some("Acme/app"));
        assert_eq!(of("acme/app"), Some("git.example.com/acme/app"));
        assert_eq!(
            of("git.example.com/acme/app"),
            Some("git.example.com/acme/app")
        );
        assert_eq!(of("Acme/other"), None);
        // The old forge's own spelling wins over the new one's without its host.
        let lower = ["acme/app", "git.example.com/acme/app"].map(|repo| Pr {
            repo: repo.into(),
            number: 6,
            ..Default::default()
        });
        let hit = find_pr(&lower, "acme/app", 6).map(|p| p.repo.as_str());
        assert_eq!(hit, Some("acme/app"));
    }

    #[test]
    fn a_tag_from_before_a_forge_move_holds_the_old_forges_prs() {
        // ar-5591: the new forge's open #5 took the place of the old #5 in a tag cut before the move,
        // and read as a PR shipped with no board row.
        let since = 1_794_384_000; // 2026-11-11
        let at = |s: &str| crate::fleet::ts(s).unwrap();
        let mut before = tag("v0.2.1", at("2026-12-18T03:24:56Z"));
        before.prs = vec![5, 6];
        // Dated by its commit, seconds before the forge records the merge.
        let mut after = tag("v0.2.2", at("2027-01-02T10:59:55Z"));
        after.sha = Some("f6".into());
        after.prs = vec![6];
        let line = Line {
            kind: "release".into(),
            repo: Some("git.example.com/acme/app".into()),
            tags: vec![after, before],
            ..Default::default()
        };
        let lines = HashMap::from([("app".to_string(), line)]);
        let prs = moved_repo_prs("tag");
        let live = HashMap::new();
        let mut links = Links {
            since,
            ..Default::default()
        };
        links.versions.insert("app".into(), Versions::default());
        let facts = Facts {
            links: Some(&links),
            ..Default::default()
        };
        let read = |items: &[Item]| {
            let g = Graph::new(Inputs {
                lines: &lines,
                channels: &[],
                items,
                prs: &prs,
                live: &live,
                registry: None,
                since,
                run_tags: &[],
            });
            let mut reds = g.check(&facts, at("2027-01-02T12:30:00Z"));
            reds.retain(|l| l.contains("board row"));
            let rows: Vec<_> = g
                .history("app", &[])
                .into_iter()
                .map(|s| s.row_ids)
                .collect();
            (reds, rows)
        };
        let gh = item("old-6", "Acme/app#6", "app:a-1");
        let fj = item("new-6", "acme/app#6", "app:a-2");
        let (reds, rows) = read(&[gh.clone(), fj]);
        assert!(reds.is_empty(), "{reds:?}");
        assert_eq!(rows, [["app:a-2"], ["app:a-1"]]);
        // Negative control: the old forge's row is no row of the new forge's #6.
        let (reds, _) = read(&[gh]);
        assert_eq!(reds, ["app v0.2.2: acme/app#6 has no board row"]);
    }
}
