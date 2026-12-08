//! Each review item's PR as the forge has it now: open, draft, merged or closed, and the CI on its
//! head commit. The answer is one read of the PR store, `schedules-sync prs all --state all --since
//! <the oldest review item's queued> --checks`: the store is the fleet's one PR reader (gh on
//! GitHub, behind the paced `gh` wrapper; api-clients.md), so the hub calls no gh of its own. An item
//! is queued before its PR is opened, and a PR's `updated_at` is never before its opening, so the
//! window holds every PR a review item can name.
//!
//! An item's refs (`pr:`, then `open_pr:`) are matched on repo and number, each store row keyed by
//! its store repo and by the repo of its URL: a repo moved on the forge keeps its old store name
//! while its new PRs record the new one (`kblack0610-lab/.dotfiles#N` against the store's
//! `Kblack0610/.dotfiles`). A bare `#N` names no repo and is never guessed.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use super::{stamp, words, Item, State};
use crate::release_graph::{pr_ref, repo_key};
use crate::session_actions::{argv, Runner};

/// One PR as the store's `--checks` answer gives it, the fields this module reads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Live {
    pub repo: String,
    pub number: u64,
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    pub draft: bool,
    /// The head commit's CI from the run ledger: `NONE`, `PENDING`, `FAIL` or `PASS`.
    pub ci: Option<String>,
    pub url: String,
}

impl Live {
    fn open(&self) -> bool {
        self.state.eq_ignore_ascii_case("OPEN")
    }

    /// The queue row's `ci` cell: `merged` or `closed` for a PR that is no longer open, `draft`
    /// for a draft, else its CI in lower case (`pass`, `pending`, `fail`, `none`).
    pub fn word(&self) -> String {
        if !self.open() {
            return self.state.to_lowercase();
        }
        if self.draft {
            return "draft".into();
        }
        self.ci
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map_or_else(|| "open".into(), str::to_lowercase)
    }
}

/// The store's PRs by (repo key, number), each under its store repo and its URL's repo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prs {
    by: HashMap<(String, u64), Live>,
}

impl Prs {
    /// The store's `prs --checks` JSON array.
    pub fn parse(json: &str) -> Result<Prs, String> {
        let rows: Vec<Live> = serde_json::from_str(json).map_err(|e| format!("{CLI} prs: {e}"))?;
        let mut by = HashMap::new();
        for p in rows.into_iter().filter(|p| p.number > 0) {
            let url_repo = pr_ref(&p.url).and_then(|(r, _)| r);
            for k in [Some(repo_key(&p.repo)), url_repo].into_iter().flatten() {
                by.insert((k, p.number), p.clone());
            }
        }
        Ok(Prs { by })
    }

    /// The PR a review item is on: of the refs that resolve, an open one, else the first. None
    /// for any other state, or when no ref names a PR the store holds.
    pub fn of(&self, item: &Item) -> Option<&Live> {
        if item.state != State::Review {
            return None;
        }
        let found: Vec<&Live> = refs(item)
            .filter_map(|r| match pr_ref(r)? {
                (Some(repo), n) => self.by.get(&(repo, n)),
                (None, _) => None,
            })
            .collect();
        found
            .iter()
            .find(|p| p.open())
            .or_else(|| found.first())
            .copied()
    }
}

/// An item's PR refs: its `pr:` words, then its `open_pr:` (agent-land sets it before its checks).
fn refs(item: &Item) -> impl Iterator<Item = &str> {
    item.pr_refs().chain(words(item.extra_str("open_pr")))
}

/// The CLI that owns the PR store.
const CLI: &str = "schedules-sync";

/// The store read for `items`' review items, None when none names a PR (nothing is run). Exit 1
/// is a stale repo named on stderr with every other repo's rows still printed, so it is an answer.
pub fn read(runner: &dyn Runner, items: &[Item]) -> Option<Result<Prs, String>> {
    let since = items
        .iter()
        .filter(|i| i.state == State::Review && refs(i).next().is_some())
        .filter_map(|i| i.queued.as_deref().and_then(stamp))
        .min()?;
    let since = since.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let args = [
        CLI, "prs", "all", "--state", "all", "--since", &since, "--checks",
    ];
    let wanted: HashSet<(String, u64)> = items
        .iter()
        .filter(|i| i.state == State::Review)
        .flat_map(refs)
        .filter_map(|r| match pr_ref(r)? {
            (Some(repo), n) => Some((repo, n)),
            (None, _) => None,
        })
        .collect();
    Some(runner.run_ok(&argv(&args), &[1]).and_then(|out| {
        // Only the PRs a review item names are kept: the window holds thousands.
        let mut prs = Prs::parse(&out)?;
        prs.by.retain(|k, _| wanted.contains(k));
        Ok(prs)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The store's answer as `schedules-sync prs --checks` prints it (gh's PR fields, the run
    /// ledger's ci): an open PR with red CI, a merged one, and a draft.
    const STORE: &str = r#"[
      {"forge":"github","repo":"Kblack0610/.dotfiles","number":5108,"state":"OPEN","draft":false,"head_sha":"93f1","url":"https://github.com/kblack0610-lab/.dotfiles/pull/5108","items":["ar-8226"],"ci":"FAIL","red":"1,2"},
      {"forge":"github","repo":"Kblack0610/.dotfiles","number":5100,"state":"MERGED","draft":false,"url":"https://github.com/kblack0610-lab/.dotfiles/pull/5100","ci":"PASS","red":"-"},
      {"forge":"github","repo":"acme/game","number":3706,"state":"OPEN","draft":true,"url":"https://github.com/acme/game/pull/3706","ci":"PENDING","red":"-"}
    ]"#;

    fn item(slug: &str, state: State, pr: &str, queued: &str) -> Item {
        let mut i: Item = serde_json::from_value(serde_json::json!({
            "slug": slug, "state": "queued", "project": "dotfiles", "queued": queued, "pr": pr,
        }))
        .unwrap();
        i.state = state;
        i
    }

    struct Fake {
        out: Result<&'static str, &'static str>,
        calls: RefCell<Vec<(String, Vec<i32>)>>,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.run_ok(argv, &[])
        }
        fn run_ok(&self, argv: &[String], ok: &[i32]) -> Result<String, String> {
            self.calls.borrow_mut().push((argv.join(" "), ok.to_vec()));
            self.out.map(String::from).map_err(String::from)
        }
    }

    fn fake(out: Result<&'static str, &'static str>) -> Fake {
        Fake {
            out,
            calls: RefCell::default(),
        }
    }

    #[test]
    fn a_review_item_reads_its_prs_state_and_ci_from_the_store() {
        let items = [
            item(
                "a",
                State::Review,
                "Kblack0610/.dotfiles#5108",
                "2026-12-05T10:00:00Z",
            ),
            item("b", State::Review, "acme/game#3706", "2026-12-03T08:00:00Z"),
            item(
                "c",
                State::Review,
                "Kblack0610/.dotfiles#5100",
                "2026-12-06T08:00:00Z",
            ),
            // Queued earlier, but running: it sets no window.
            item(
                "d",
                State::Running,
                "Kblack0610/.dotfiles#5108",
                "2026-11-01T00:00:00Z",
            ),
        ];
        let f = fake(Ok(STORE));
        let prs = read(&f, &items).expect("review items name PRs").unwrap();
        assert_eq!(
            *f.calls.borrow(),
            vec![(
                "schedules-sync prs all --state all --since 2026-12-03T08:00:00Z --checks".into(),
                vec![1]
            )],
            "one read, from the oldest review item's queued, with a stale repo's exit 1 an answer"
        );
        let word = |i: &Item| prs.of(i).map(Live::word);
        assert_eq!(word(&items[0]).as_deref(), Some("fail"));
        assert_eq!(prs.of(&items[0]).unwrap().state, "OPEN");
        assert_eq!(word(&items[1]).as_deref(), Some("draft"));
        assert_eq!(word(&items[2]).as_deref(), Some("merged"));
        assert_eq!(
            word(&items[3]),
            None,
            "only a review item reads its PR here"
        );
    }

    #[test]
    fn a_moved_repos_new_name_finds_its_pr_by_the_url_and_a_bare_number_never_guesses() {
        let prs = Prs::parse(STORE).unwrap();
        let at = "2026-12-05T10:00:00Z";
        let moved = item("a", State::Review, "kblack0610-lab/.dotfiles#5108", at);
        assert_eq!(prs.of(&moved).map(Live::word).as_deref(), Some("fail"));
        assert_eq!(prs.of(&item("b", State::Review, "#5108", at)), None);
        assert_eq!(
            prs.of(&item("c", State::Review, "Kblack0610/.dotfiles#9", at)),
            None
        );
    }

    #[test]
    fn of_two_prs_the_open_one_is_shown_and_open_pr_counts_as_a_ref() {
        let prs = Prs::parse(STORE).unwrap();
        let at = "2026-12-05T10:00:00Z";
        let both = item(
            "a",
            State::Review,
            "Kblack0610/.dotfiles#5100 Kblack0610/.dotfiles#5108",
            at,
        );
        assert_eq!(prs.of(&both).unwrap().number, 5108);
        let mut open_pr = item("b", State::Review, "", at);
        open_pr
            .extra
            .insert("open_pr".into(), serde_json::json!("acme/game#3706"));
        assert_eq!(prs.of(&open_pr).unwrap().number, 3706);
    }

    #[test]
    fn no_review_item_with_a_pr_runs_nothing_and_a_failed_read_says_so() {
        let f = fake(Ok(STORE));
        let items = [item("a", State::Review, "", "2026-12-05T10:00:00Z")];
        assert!(read(&f, &items).is_none());
        assert!(f.calls.borrow().is_empty());
        let items = [item(
            "a",
            State::Review,
            "Kblack0610/.dotfiles#1",
            "2026-12-05T10:00:00Z",
        )];
        let err = read(&fake(Err("schedules-sync: boom")), &items).unwrap();
        assert_eq!(err, Err("schedules-sync: boom".into()));
        assert!(read(&fake(Ok("not json")), &items).unwrap().is_err());
    }

    #[test]
    fn an_open_pr_with_no_ci_word_reads_open() {
        let p = Live {
            state: "OPEN".into(),
            ..Live::default()
        };
        assert_eq!(p.word(), "open");
        let p = Live {
            state: "CLOSED".into(),
            ci: Some("PASS".into()),
            ..Live::default()
        };
        assert_eq!(p.word(), "closed");
    }
}
