//! Each review item's PR as the forge has it now: open, draft, merged or closed, and the CI on its
//! head commit. The answer is one read of the PR store, `schedules-sync prs all --state all
//! --checks`: the store is the fleet's one PR reader (gh on GitHub, behind the paced `gh` wrapper;
//! api-clients.md), so the hub calls no gh of its own. The read is about a second whatever its
//! window (the run ledger's join is the cost), so it takes every PR, and an item on an old PR still
//! finds it; `kept` holds one answer a minute for the process.
//!
//! An item's refs (`pr:`, then `open_pr:`) are matched on repo and number, each store row keyed by
//! its store repo and by the repo of its URL: a repo moved on the forge keeps its old store name
//! while its new PRs record the new one (`kblack0610-lab/.dotfiles#N` against the store's
//! `Kblack0610/.dotfiles`). A bare `#N` names no repo and is never guessed.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::{words, Item, State};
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

    /// What the PR is when its CI is not the news: `merged` or `closed` for one no longer open,
    /// `draft` for a draft. None for an open PR, and for a row with no state.
    pub fn settled(&self) -> Option<String> {
        let state = self.state.trim();
        if state.is_empty() || (self.open() && !self.draft) {
            return None;
        }
        Some(if self.open() {
            "draft".into()
        } else {
            state.to_lowercase()
        })
    }

    /// An open PR's CI as the store has it, in lower case (`pass`, `pending`, `fail`, `none`),
    /// else `open`. The store syncs every 10 minutes, so the queue row prefers its live session's
    /// CI word to this one. None for a row with no state.
    pub fn ci_word(&self) -> Option<String> {
        if self.state.trim().is_empty() {
            return None;
        }
        Some(
            self.ci
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .map_or_else(|| "open".into(), str::to_lowercase),
        )
    }

    /// The queue row's `ci` cell with no session to ask: `settled`, else `ci_word`.
    pub fn word(&self) -> Option<String> {
        self.settled().or_else(|| self.ci_word())
    }
}

/// The store's PRs by (repo key, number), each under its store repo and its URL's repo. A moved
/// repo keeps its numbers, so both names lead to the one PR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prs {
    by: HashMap<(String, u64), Arc<Live>>,
}

impl Prs {
    /// The store's `prs --checks` JSON array. A row of another shape (a null where a bool goes) is
    /// skipped, never the whole answer.
    pub fn parse(json: &str) -> Result<Prs, String> {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(json).map_err(|e| format!("{CLI} prs: {e}"))?;
        let mut by = HashMap::new();
        let rows = rows
            .into_iter()
            .filter_map(|v| serde_json::from_value::<Live>(v).ok());
        for p in rows.filter(|p| p.number > 0).map(Arc::new) {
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
        let found: Vec<&Live> = named(item)
            .filter_map(|k| self.by.get(&k))
            .map(|p| &**p)
            .collect();
        found
            .iter()
            .find(|p| p.open())
            .or_else(|| found.first())
            .copied()
    }
}

/// An item's PR refs that name a repo, as (repo key, number): its `pr:` words, then its
/// `open_pr:` (agent-land sets it before its checks).
fn named(item: &Item) -> impl Iterator<Item = (String, u64)> + '_ {
    let refs = item.pr_refs().chain(words(item.extra_str("open_pr")));
    refs.filter_map(|r| match pr_ref(r)? {
        (Some(repo), n) => Some((repo, n)),
        (None, _) => None,
    })
}

/// Some review item names a PR, so the store is worth reading.
pub fn wanted(items: &[Item]) -> bool {
    items
        .iter()
        .any(|i| i.state == State::Review && named(i).next().is_some())
}

/// The CLI that owns the PR store.
const CLI: &str = "schedules-sync";

/// The store read, None when no review item names a PR (nothing is run). Exit 1 is a stale repo
/// named on stderr with every other repo's rows still printed, so it is an answer.
pub fn read(runner: &dyn Runner, items: &[Item]) -> Option<Result<Prs, String>> {
    wanted(items).then(|| read_store(runner))
}

/// The store read itself, for a caller that keeps its own answer and asks `wanted` first.
pub fn read_store(runner: &dyn Runner) -> Result<Prs, String> {
    let args = [CLI, "prs", "all", "--state", "all", "--checks"];
    runner
        .run_ok(&argv(&args), &[1])
        .and_then(|out| Prs::parse(&out))
}

/// The kept answer, and whether a caller is reading a new one now.
struct Store {
    answer: Option<(Instant, Result<Arc<Prs>, String>)>,
    reading: bool,
}
static STORE: Mutex<Store> = Mutex::new(Store {
    answer: None,
    reading: false,
});
static READ_DONE: Condvar = Condvar::new();
// mechanism: the store syncs every 10 minutes and a read is a second of CPU, so a queue read on
// every queue file write (the hub TUI) or request (agent-web) reuses one answer for a minute
const KEEP: Duration = Duration::from_secs(60);

/// Ends a read: stores its answer (none when the read panicked, so the next caller reads again),
/// clears `reading` and wakes the callers that had no answer to use.
struct Reading(Option<Result<Arc<Prs>, String>>);

impl Drop for Reading {
    fn drop(&mut self) {
        let mut k = STORE.lock().unwrap_or_else(|e| e.into_inner());
        k.reading = false;
        if let Some(r) = self.0.take() {
            k.answer = Some((Instant::now(), r));
        }
        READ_DONE.notify_all();
    }
}

/// `read`, one answer kept a minute for the process, a failed one too, so a broken store is named
/// and not read on every refresh. One caller reads at a time, outside the lock: while it does, the
/// others get the old answer, and wait for it only when there is none yet.
pub fn kept(runner: &dyn Runner, items: &[Item]) -> Option<Result<Arc<Prs>, String>> {
    if !wanted(items) {
        return None;
    }
    let mut k = STORE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some((at, r)) = &k.answer {
            if k.reading || at.elapsed() < KEEP {
                return Some(r.clone());
            }
        }
        if !k.reading {
            break;
        }
        k = READ_DONE.wait(k).unwrap_or_else(|e| e.into_inner());
    }
    k.reading = true;
    drop(k);
    let mut done = Reading(None);
    let r = read(runner, items)?.map(Arc::new);
    done.0 = Some(r.clone());
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::fixture::item;
    use std::cell::RefCell;

    /// The store's answer as `schedules-sync prs --checks` prints it (gh's PR fields, the run
    /// ledger's ci): an open PR with red CI, a merged one, a draft, and a row of another shape.
    const STORE: &str = r#"[
      {"forge":"github","repo":"Kblack0610/.dotfiles","number":5108,"state":"OPEN","draft":false,"head_sha":"93f1","url":"https://github.com/kblack0610-lab/.dotfiles/pull/5108","items":["ar-8226"],"ci":"FAIL","red":"1,2"},
      {"forge":"github","repo":"Kblack0610/.dotfiles","number":5100,"state":"MERGED","draft":false,"url":"https://github.com/kblack0610-lab/.dotfiles/pull/5100","ci":"PASS","red":"-"},
      {"forge":"github","repo":"acme/game","number":3706,"state":"OPEN","draft":true,"url":"https://github.com/acme/game/pull/3706","ci":"PENDING","red":"-"},
      {"forge":"github","repo":"acme/game","number":3707,"state":"OPEN","draft":null,"url":"https://github.com/acme/game/pull/3707"}
    ]"#;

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
            item("a", State::Review)
                .project("dotfiles")
                .queued("2026-12-05T10:00:00Z")
                .pr("Kblack0610/.dotfiles#5108"),
            item("b", State::Review)
                .project("dotfiles")
                .queued("2026-12-03T08:00:00Z")
                .pr("acme/game#3706"),
            item("c", State::Review)
                .project("dotfiles")
                .queued("2026-12-06T08:00:00Z")
                .pr("Kblack0610/.dotfiles#5100"),
            // Running: its PR is the session's, not read here.
            item("d", State::Running)
                .project("dotfiles")
                .queued("2026-11-01T00:00:00Z")
                .pr("Kblack0610/.dotfiles#5108"),
        ];
        let f = fake(Ok(STORE));
        let prs = read(&f, &items).expect("review items name PRs").unwrap();
        assert_eq!(
            *f.calls.borrow(),
            vec![(
                "schedules-sync prs all --state all --checks".into(),
                vec![1]
            )],
            "one read of every PR, a stale repo's exit 1 an answer"
        );
        let word = |i: &Item| prs.of(i).and_then(Live::word);
        assert_eq!(word(&items[0]).as_deref(), Some("fail"));
        assert_eq!(prs.of(&items[0]).unwrap().state, "OPEN");
        assert_eq!(word(&items[1]).as_deref(), Some("draft"));
        assert_eq!(word(&items[2]).as_deref(), Some("merged"));
        assert_eq!(
            word(&items[3]),
            None,
            "only a review item reads its PR here"
        );
        let odd = item("e", State::Review)
            .project("dotfiles")
            .queued("2026-12-05T10:00:00Z")
            .pr("acme/game#3707");
        assert_eq!(
            prs.of(&odd),
            None,
            "a row of another shape is skipped, the rest kept"
        );
    }

    #[test]
    fn a_moved_repos_new_name_finds_its_pr_by_the_url_and_a_bare_number_never_guesses() {
        let prs = Prs::parse(STORE).unwrap();
        let at = "2026-12-05T10:00:00Z";
        let moved = item("a", State::Review)
            .project("dotfiles")
            .queued(at)
            .pr("kblack0610-lab/.dotfiles#5108");
        assert_eq!(prs.of(&moved).and_then(Live::word).as_deref(), Some("fail"));
        assert_eq!(
            prs.of(&item("b", State::Review)
                .project("dotfiles")
                .queued(at)
                .pr("#5108")),
            None
        );
        assert_eq!(
            prs.of(&item("c", State::Review)
                .project("dotfiles")
                .queued(at)
                .pr("Kblack0610/.dotfiles#9")),
            None
        );
    }

    #[test]
    fn of_two_prs_the_open_one_is_shown_and_open_pr_counts_as_a_ref() {
        let prs = Prs::parse(STORE).unwrap();
        let at = "2026-12-05T10:00:00Z";
        let both = item("a", State::Review)
            .project("dotfiles")
            .queued(at)
            .pr("Kblack0610/.dotfiles#5100 Kblack0610/.dotfiles#5108");
        assert_eq!(prs.of(&both).unwrap().number, 5108);
        let mut open_pr = item("b", State::Review)
            .project("dotfiles")
            .queued(at)
            .pr("");
        open_pr
            .extra
            .insert("open_pr".into(), serde_json::json!("acme/game#3706"));
        assert_eq!(prs.of(&open_pr).unwrap().number, 3706);
    }

    #[test]
    fn no_review_item_with_a_pr_runs_nothing_and_a_failed_read_says_so() {
        let f = fake(Ok(STORE));
        let items = [item("a", State::Review)
            .project("dotfiles")
            .queued("2026-12-05T10:00:00Z")
            .pr("")];
        assert!(read(&f, &items).is_none());
        assert!(kept(&f, &items).is_none());
        assert!(f.calls.borrow().is_empty());
        let items = [item("a", State::Review)
            .project("dotfiles")
            .queued("2026-12-05T10:00:00Z")
            .pr("Kblack0610/.dotfiles#1")];
        let err = read(&fake(Err("schedules-sync: boom")), &items).unwrap();
        assert_eq!(err, Err("schedules-sync: boom".into()));
        assert!(read(&fake(Ok("not json")), &items).unwrap().is_err());
    }

    #[test]
    fn an_open_pr_with_no_ci_word_reads_open_and_a_row_with_no_state_says_nothing() {
        let p = Live {
            state: "OPEN".into(),
            ..Live::default()
        };
        assert_eq!(p.word().as_deref(), Some("open"));
        let p = Live {
            state: "CLOSED".into(),
            ci: Some("PASS".into()),
            ..Live::default()
        };
        assert_eq!(p.word().as_deref(), Some("closed"));
        assert_eq!(
            Live::default().word(),
            None,
            "no state: the session's word shows"
        );
    }
}
