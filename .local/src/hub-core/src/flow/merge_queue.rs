//! GitHub's merge queue, drawn under the rail's "on a PR" by both hubs: each PR waiting to merge in
//! merge order, its state, how long it has waited and GitHub's estimate. The read is the PR store's
//! `sync.json`, whose one writer is `schedules-sync` (`merge_queue_*` on a repo with a queue), so the
//! hub calls no GitHub of its own and every line says how old the read is.

use std::collections::BTreeMap;

use agent_core::transcript::iso_epoch;
use serde::Deserialize;

use super::{snapshot_age, Rail, STALE_SECS};
use crate::display::Shown;
use crate::reading::{NOT_READ, NO_DATA};
use crate::view::{Cell, Col, Part, Row, Run, Table, Tile, Tone};

/// The rail's state the queue is drawn under: on a PR.
pub const STATE: &str = "review";

/// The PR store's sync state, the part read here.
#[derive(Deserialize)]
struct Sync {
    repos: BTreeMap<String, Repo>,
}

/// One repo's queue as the store keeps it; `merge_queue_at` is there only for a repo with a queue.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Repo {
    merge_queue_at: Option<String>,
    merge_queue_url: Option<String>,
    merge_queue_entries: Vec<Entry>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Entry {
    number: u64,
    title: Option<String>,
    url: Option<String>,
    position: Option<u64>,
    state: Option<String>,
    enqueued_at: Option<String>,
    eta_s: Option<i64>,
}

/// The queues of one read, by repo, or why there is none.
#[derive(Clone, Debug, PartialEq)]
pub struct Queues(Result<BTreeMap<String, Repo>, String>);

impl Queues {
    /// The PR store's answer now.
    pub fn read() -> Queues {
        let file = crate::release_graph::prs_dir().join("sync.json");
        Queues::of(std::fs::read_to_string(file).map_err(|e| e.to_string()))
    }

    fn of(text: Result<String, String>) -> Queues {
        Queues(
            text.and_then(|t| serde_json::from_str::<Sync>(&t).map_err(|e| e.to_string()))
                .map(|s| {
                    let queued = |r: &Repo| r.merge_queue_at.is_some();
                    s.repos.into_iter().filter(|(_, r)| queued(r)).collect()
                }),
        )
    }

    /// The queue as a hub draws it at `now`: a line per repo (how many wait, the read's age, GitHub's
    /// own page), then one table of every PR. An empty, a stale and a failed read each say so.
    pub fn parts(&self, now: i64) -> Vec<Part> {
        let repos = match &self.0 {
            Ok(r) if r.is_empty() => {
                return vec![Part::Tiles {
                    tiles: vec![Tile::figure("Merge queue", NO_DATA, Tone::Warn)],
                }]
            }
            Ok(r) => r,
            Err(e) => {
                let why = format!("{NOT_READ}: {e}");
                return vec![Part::Tiles {
                    tiles: vec![Tile::figure("Merge queue", &why, Tone::Bad)],
                }];
            }
        };
        let mut out: Vec<Part> = repos.iter().map(|(n, r)| r.line(n, now)).collect();
        let rows: Vec<Row> = repos
            .iter()
            .flat_map(|(name, r)| r.merge_queue_entries.iter().map(|e| e.row(name, now)))
            .collect();
        if !rows.is_empty() {
            out.push(Part::table(Table {
                id: "flow-merge-queue",
                cols: cols(),
                rows,
                ..Table::default()
            }));
        }
        out
    }
}

impl Rail {
    /// The rail with the merge queue under its "on a PR", as read, aged at `now`.
    pub fn with_merge_queue(mut self, queues: Queues, now: i64) -> Rail {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.key == STATE) {
            n.merge_queue = Some((queues, now));
        }
        self
    }
}

impl Repo {
    fn line(&self, name: &str, now: i64) -> Part {
        let n = self.merge_queue_entries.len();
        let age = secs_since(self.merge_queue_at.as_deref(), now);
        let stale = age.is_none_or(|a| a > STALE_SECS);
        let count = match (n, stale) {
            (0, false) => "Nothing is waiting to merge".to_string(),
            (0, true) => "nothing was waiting".to_string(),
            _ => format!("{n} waiting to merge"),
        };
        let read = age.map_or_else(
            || "read at no known time".to_string(),
            |a| format!("read {} ago", snapshot_age(a).full()),
        );
        let mut runs = vec![
            Run::new("Merge queue", Tone::Head),
            Run::new(name, Tone::Dim),
            Run::new(&count, Tone::Plain),
            if stale {
                Run::new(&format!("stale, {read}"), Tone::Warn)
            } else {
                Run::new(&read, Tone::Dim)
            },
        ];
        if let Some(u) = &self.merge_queue_url {
            runs.push(Run::link("live on GitHub", u.clone()));
        }
        Part::Line { runs }
    }
}

impl Entry {
    fn row(&self, repo: &str, now: i64) -> Row {
        let (word, tone) = state(self.state.as_deref().unwrap_or("-"));
        let title = self.title.as_deref().unwrap_or("-");
        let short = repo.rsplit('/').next().unwrap_or(repo);
        let age = |s: Option<i64>| s.map_or("-".into(), |s| snapshot_age(s).full().to_string());
        Row::of(vec![
            Cell::new(&self.position.map_or("-".into(), |p| p.to_string())),
            Cell {
                href: self.url.clone(),
                ..Cell::new(&format!("{short}#{}", self.number))
            },
            Cell {
                tip: Some(Shown::note_kept(title)),
                ..Cell::new(title)
            },
            Cell::tone(&word, tone),
            Cell::new(&age(secs_since(self.enqueued_at.as_deref(), now))),
            Cell::new(&age(self.eta_s)),
        ])
    }
}

fn cols() -> Vec<Col> {
    vec![
        Col::new("place", "place", true, 0),
        Col::new("pr", "PR", false, 0),
        Col::new("title", "title", false, 0).flex(16).lead(),
        Col::new("state", "state", false, 0).pill(),
        Col::new("waited", "waited", true, 1).named(),
        Col::new("estimate", "estimate", true, 2).named(),
    ]
}

/// GitHub's `MergeQueueEntryState` in plain words; one it adds later shows as sent.
fn state(raw: &str) -> (String, Tone) {
    let (word, tone) = match raw {
        "AWAITING_CHECKS" => ("building", Tone::Plain),
        "QUEUED" => ("waiting", Tone::Dim),
        "UNMERGEABLE" => ("cannot merge", Tone::Warn),
        "MERGEABLE" => ("ready", Tone::Ok),
        "LOCKED" => ("merging", Tone::Ok),
        other => (other, Tone::Plain),
    };
    (word.to_string(), tone)
}

/// Seconds from the UTC stamp `at` to `now`, never below 0; None for no stamp or an unreadable one.
fn secs_since(at: Option<&str>, now: i64) -> Option<i64> {
    let at = i64::try_from(iso_epoch(at?)?).ok()?;
    Some((now - at).max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2025-11-06T12:00:00Z";

    fn now() -> i64 {
        i64::try_from(iso_epoch(AT).unwrap()).unwrap()
    }

    fn queues(json: &str) -> Queues {
        Queues::of(Ok(json.into()))
    }

    fn repo(at: &str, entries: &str) -> Queues {
        queues(&format!(
            r#"{{"repos":{{"o/plain":{{"synced_at":"{AT}","error":null}},"o/game":{{"merge_queue_at":"{at}",
            "merge_queue_url":"https://github.com/o/game/queue/main","merge_queue_entries":[{entries}]}}}}}}"#
        ))
    }

    /// Each line's words and each row's cells, as a hub prints them.
    fn said(q: &Queues) -> Vec<String> {
        let join = |v: Vec<&str>, by: &str| v.join(by);
        q.parts(now())
            .iter()
            .flat_map(|p| match p {
                Part::Line { runs } => {
                    vec![join(runs.iter().map(|r| r.text.full()).collect(), " ")]
                }
                Part::Tiles { tiles } => tiles
                    .iter()
                    .map(|tile| format!("{} {}", tile.label.full(), tile.value.full()))
                    .collect(),
                Part::Table(t) => (t.rows.iter())
                    .map(|r| join(r.cells.iter().map(|c| c.value.as_str()).collect(), " | "))
                    .collect(),
                _ => panic!("a part the queue does not draw"),
            })
            .collect()
    }

    const TWO: &str = r#"
        {"number":9,"title":"nine","url":"https://github.com/o/game/pull/9","position":1,
         "state":"AWAITING_CHECKS","enqueued_at":"2025-11-06T11:40:00Z","eta_s":641},
        {"number":5,"title":"five","position":2,"state":"UNMERGEABLE","enqueued_at":null,"eta_s":null}"#;

    #[test]
    fn the_queue_reads_in_merge_order_with_each_prs_state_wait_and_estimate() {
        let q = repo("2025-11-06T11:57:00Z", TWO);
        assert_eq!(
            said(&q),
            [
                "Merge queue o/game 2 waiting to merge read 3m ago live on GitHub",
                "1 | game#9 | nine | building | 20m | 10m",
                "2 | game#5 | five | cannot merge | - | -",
            ],
            "a repo with no queue (o/plain) has no line, and #9 leads #5"
        );
        let parts = q.parts(now());
        let Part::Table(t) = &parts[1] else {
            panic!("no table")
        };
        let href = t.rows[0].cells[1].href.as_deref();
        assert_eq!(href, Some("https://github.com/o/game/pull/9"));
        assert_eq!(t.rows[1].cells[3].tone, Tone::Warn);
    }

    #[test]
    fn an_empty_a_stale_and_a_failed_read_each_say_so() {
        let line =
            "Merge queue o/game Nothing is waiting to merge read under 1m ago live on GitHub";
        assert_eq!(said(&repo(AT, "")), [line]);
        let old = said(&repo("2025-11-06T10:00:00Z", ""));
        assert_eq!(
            old,
            ["Merge queue o/game nothing was waiting stale, read 2h ago live on GitHub"]
        );
        // A stale read keeps its rows: the last known order, marked.
        assert_eq!(said(&repo("2025-11-06T10:00:00Z", TWO)).len(), 3);
        assert_eq!(
            said(&queues(r#"{"repos":{}}"#)),
            [format!("Merge queue {NO_DATA}")]
        );
        for q in [queues("{"), Queues::of(Err("no such file".into()))] {
            let s = said(&q);
            assert!(s.len() == 1 && s[0].starts_with(&format!("Merge queue {NOT_READ}: ")));
        }
    }

    #[test]
    fn a_state_github_adds_shows_as_sent() {
        assert_eq!(state("LOCKED").0, "merging");
        assert_eq!(state("PAUSED").0, "PAUSED");
    }

    #[test]
    fn the_stale_line_is_the_stores_own() {
        let conf = include_str!("../../../schedules-sync/schedules_sync/config.py");
        let line = conf
            .lines()
            .find_map(|l| l.strip_prefix("STALE = timedelta(minutes="));
        let min = line.and_then(|l| l.split(')').next()).unwrap();
        assert_eq!(STALE_SECS, min.parse::<i64>().unwrap() * 60);
    }

    #[test]
    fn the_rail_carries_the_queue_under_on_a_pr_only() {
        use crate::flow::tests::{build, queue, stages};
        let r = build(Some(&queue()), None, &stages());
        let r = r.with_merge_queue(repo(AT, TWO), now());
        let with = r.nodes.iter().filter(|n| n.merge_queue.is_some());
        let keys: Vec<&str> = with.map(|n| n.key.as_str()).collect();
        assert_eq!(keys, [STATE]);
        assert_eq!(crate::flow::figures::under(r.node(STATE).unwrap()).len(), 2);
    }
}
