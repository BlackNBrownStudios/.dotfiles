//! Infra's CI Tests, its Flake table, both surfaces: each case's verdict, fails over runs, Wilson
//! bound, flips, cause and code patterns, read from `flake.json` (`flake::flake_json`), which
//! `hub-cases score` writes after each sync. The score is computed in `flake` and only read here;
//! no number is recomputed. The file holds every case of every repo (over 16 MB), so it is parsed
//! once per change of its mtime and size and kept, and a surface asks `read` on each draw.
//!
//! | reading                     | what the page shows                                           |
//! |-----------------------------|---------------------------------------------------------------|
//! | the file parses             | the repo's rows, worst first, and the gate false-red line     |
//! | `generated_at` over 36 h    | a stale line: the score stopped (`FLAKE_STALE_SECS`)                |
//! | no file                     | a missing line, a warning (this machine never scored)         |
//! | the file does not parse     | the parse error, red, with no rows                            |
//!
//! `patterns` are the cause table's static code patterns a case's class contains; the score does
//! not write them yet, so the column reads `-` until it does. A file from before 2026-12-07 still
//! carries each case's `flipped` commits; nothing reads them, and the next score drops them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::releases::Level;
use crate::table::{Row, Sum, Val};

/// A `flake.json` older than this has stopped being refreshed: the score runs after every
/// `schedules-sync`, about every 10 minutes, so 36 h is a day and a half of misses.
pub const FLAKE_STALE_SECS: i64 = 36 * 3600;

/// One case of the table.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Entry {
    pub case: String,
    pub class: String,
    /// `stable`, `thin`, `flaky` or `broken`.
    pub verdict: String,
    pub level: Level,
    /// Fails that count as flake evidence, and the clean executions they are out of.
    pub f: u64,
    pub n: u64,
    /// `f/n` as a row draws it.
    pub fails: Shown,
    /// The Wilson 95% upper bound of the fail rate, 0 to 1.
    pub upper: f64,
    /// `upper` as a percent, one decimal.
    pub bound: Shown,
    pub flip_count: u64,
    /// Flips as a row draws them: the count, with an `o` after it when a batch fail passed alone.
    pub flips: Shown,
    /// The cause's name in the cause table, empty when the case has none.
    #[serde(rename = "cause")]
    pub cause_id: String,
    /// The cause table's code patterns the case's class contains.
    #[serde(rename = "patterns")]
    pub pattern_keys: Vec<String>,
}

impl Entry {
    /// A broken case is red, a flaky one amber, a stable one green; thin is neither.
    fn level_of(verdict: &str) -> Level {
        match verdict {
            "broken" => Level::Bad,
            "flaky" => Level::Warn,
            "stable" => Level::Ok,
            _ => Level::Neutral,
        }
    }

    /// The verdict's rank, worst first: the sort the table opens on.
    fn rank_of(verdict: &str) -> u8 {
        match verdict {
            "broken" => 0,
            "flaky" => 1,
            "thin" => 2,
            "stable" => 3,
            _ => 4,
        }
    }
}

impl Row for Entry {
    const COLUMNS: &'static [&'static str] = &[
        "case", "verdict", "fails", "bound", "flips", "cause", "patterns",
    ];
    /// `flagged` is flaky and broken: the cases that need a look. `all` lists the stable and thin
    /// ones too (over 20 000 for two repos).
    const STATES: &'static [&'static str] =
        &["flagged", "flaky", "broken", "thin", "stable", "all"];
    const FACETS: &'static [&'static str] = &["verdict", "cause"];
    const KEY: &'static [&'static str] = &["case"];
    const SUMS: &'static [(&'static str, Sum)] = &[("fails", Sum::Count), ("flips", Sum::Count)];
    const LEAD: &'static str = "case";
    const GLANCE: &'static [&'static str] = &["verdict", "fails", "cause"];
    const STATUS: &'static str = "verdict";

    fn val(&self, col: &str) -> Val {
        match col {
            "case" => Val::word(&self.case),
            "verdict" => Val::word(&self.verdict),
            "fails" => Val::Num(self.f as f64),
            "bound" => Val::Num(self.upper),
            "flips" => Val::Num(self.flip_count as f64),
            "cause" => Val::word(&self.cause_id),
            "patterns" => Val::word(&self.pattern_keys.join(",")),
            _ => Val::None,
        }
    }

    /// `patterns` match one at a time, so `patterns:wait` finds a case that also has `clock`.
    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "patterns" => self.pattern_keys.iter().map(|p| Val::word(p)).collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "all" => true,
            "flagged" => self.in_default(),
            v => self.verdict == v,
        }
    }

    fn in_default(&self) -> bool {
        matches!(self.verdict.as_str(), "flaky" | "broken")
    }

    /// The sort a verdict has beside its words: broken above flaky above thin above stable.
    fn rank(&self, col: &str) -> Val {
        match col {
            "verdict" => Val::Num(Entry::rank_of(&self.verdict) as f64),
            c => self.val(c),
        }
    }

    /// The case's class is searched too.
    fn text(&self) -> String {
        format!("{}\n{}\n{}", self.case, self.class, self.cause_id).to_lowercase()
    }
}

/// The gate's false-red rate over the policy window, as the score wrote it.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Window {
    pub days: i64,
    pub budget: f64,
    pub runs: u64,
    pub false_red: u64,
    pub rate: f64,
    pub over: bool,
    /// The false-red runs, oldest first; empty in a file from before the score named them.
    pub false_red_runs: Vec<FalseRedRun>,
}

/// One false-red gate run: its id and the classes that went red in it.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct FalseRedRun {
    pub run: u64,
    pub classes: Vec<String>,
}

/// One repo's score: its table and its gate line.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Repo {
    pub generated_at: i64,
    pub lift_bound: f64,
    /// None in a file from before the window was scored.
    pub window: Option<Window>,
    /// Worst first: verdict, then the bound, then the name.
    pub cases: Vec<Entry>,
}

/// `flake.json`: every scored repo.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct File {
    pub generated_at: i64,
    pub repos: BTreeMap<String, Repo>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawFile {
    generated_at: i64,
    repos: BTreeMap<String, RawRepo>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawRepo {
    generated_at: i64,
    lift_bound: f64,
    false_red_window: Option<Window>,
    cases: BTreeMap<String, RawCase>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawCase {
    class: String,
    fullname: String,
    cause: Option<String>,
    patterns: Vec<String>,
    pooled: RawBlock,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawBlock {
    n: u64,
    f: u64,
    flips: u64,
    order_flips: u64,
    upper: f64,
    verdict: String,
}

fn entry(key: String, c: RawCase) -> Entry {
    let b = c.pooled;
    Entry {
        case: if c.fullname.is_empty() {
            key
        } else {
            c.fullname
        },
        class: c.class,
        level: Entry::level_of(&b.verdict),
        fails: Shown::chip(&format!("{}/{}", b.f, b.n)),
        bound: Shown::chip(&format!("{:.1}%", 100.0 * b.upper)),
        flips: Shown::chip(&format!(
            "{}{}",
            b.flips,
            if b.order_flips > 0 { "o" } else { "" }
        )),
        flip_count: b.flips,
        verdict: b.verdict,
        f: b.f,
        n: b.n,
        upper: b.upper,
        cause_id: c.cause.unwrap_or_default(),
        pattern_keys: c.patterns,
    }
}

/// The file's repos and their cases, or why `text` is not a `flake.json`.
pub fn parse(text: &str) -> Result<File, String> {
    let raw: RawFile = serde_json::from_str(text).map_err(|e| format!("flake.json: {e}"))?;
    let repos = raw
        .repos
        .into_iter()
        .map(|(name, r)| {
            let mut cases: Vec<Entry> = r.cases.into_iter().map(|(k, c)| entry(k, c)).collect();
            cases.sort_by(|a, b| {
                Entry::rank_of(&a.verdict)
                    .cmp(&Entry::rank_of(&b.verdict))
                    .then_with(|| b.upper.total_cmp(&a.upper))
                    .then_with(|| a.case.cmp(&b.case))
            });
            let repo = Repo {
                generated_at: if r.generated_at > 0 {
                    r.generated_at
                } else {
                    raw.generated_at
                },
                lift_bound: r.lift_bound,
                window: r.false_red_window,
                cases,
            };
            (name, repo)
        })
        .collect();
    Ok(File {
        generated_at: raw.generated_at,
        repos,
    })
}

impl Window {
    /// `gate false-red, 7 days: 22 of 1,015 (2.2%)  budget 0.5%`.
    pub fn says(&self) -> String {
        format!(
            "gate false-red, {} days: {} of {} ({:.1}%)  budget {:.1}%",
            self.days,
            crate::deliverables::grouped(self.false_red),
            crate::deliverables::grouped(self.runs),
            100.0 * self.rate,
            100.0 * self.budget
        )
    }

    pub fn level(&self) -> Level {
        if self.over {
            Level::Bad
        } else {
            Level::Ok
        }
    }
}

impl File {
    /// The repo `name` names, without regard to case.
    pub fn repo(&self, name: &str) -> Option<&Repo> {
        self.repos
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, r)| r)
    }

    /// Why a reader should not trust the file's age: the score stopped.
    pub fn stale(&self, now: i64) -> Option<String> {
        let age = now - self.generated_at;
        (age > FLAKE_STALE_SECS).then(|| {
            format!(
                "flake.json is {} h old (over {} h): the score runs after each schedules-sync, \
                 so it has stopped (docs/operations/test-ledger.md, Troubleshooting)",
                age / 3600,
                FLAKE_STALE_SECS / 3600
            )
        })
    }
}

/// What a read of the file produced.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub file: Option<Arc<File>>,
    /// Why the file did not parse, or could not be read when it exists.
    pub error: Option<Shown>,
    /// No file at all.
    pub missing: bool,
}

type Kept = Option<(PathBuf, SystemTime, u64, Result<Arc<File>, String>)>;
static KEPT: Mutex<Kept> = Mutex::new(None);

/// The file at `path`, parsed once per change of its modified time and size.
pub fn read(path: &Path) -> Reading {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Reading {
                missing: true,
                ..Default::default()
            }
        }
        Err(e) => {
            return Reading {
                error: Some(Shown::note(&format!("flake.json: {e}"))),
                ..Default::default()
            }
        }
    };
    let stamp = (
        meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        meta.len(),
    );
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, m, l, r)) = kept.as_ref() {
        if p == path && (*m, *l) == stamp {
            return of(r.clone());
        }
    }
    let r = std::fs::read_to_string(path)
        .map_err(|e| format!("flake.json: {e}"))
        .and_then(|t| parse(&t))
        .map(Arc::new);
    *kept = Some((path.to_path_buf(), stamp.0, stamp.1, r.clone()));
    of(r)
}

fn of(r: Result<Arc<File>, String>) -> Reading {
    match r {
        Ok(f) => Reading {
            file: Some(f),
            ..Default::default()
        },
        Err(e) => Reading {
            error: Some(Shown::note(&e)),
            ..Default::default()
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::table::View;

    const NOW: i64 = 1_796_000_000;

    /// A score of one repo: a flaky case (an order flip among its flips), a broken one and a stable
    /// one, over a gate window that is over its budget.
    pub(crate) fn fixture(generated_at: i64) -> String {
        format!(
            r#"{{"generated_at":{generated_at},"repos":{{"Org/yard":{{
 "generated_at":{generated_at},"lift_bound":0.05,
 "false_red_window":{{"days":7,"from":1,"budget":0.005,"budget_from":"policy","runs":1015,"false_red":22,"rate":0.0217,"over":true}},
 "cases":{{
  "Yard.Gate.Opens":{{"class":"Yard.Gate","fullname":"Yard.Gate.Opens","cause":"clock",
    "patterns":["wait","clock"],
    "pooled":{{"n":400,"f":9,"flips":3,"order_flips":1,"upper":0.041,"verdict":"flaky"}},
    "flipped":[{{"sha":"aaaaaaa1111","run":11,"at":{NOW}}}]}},
  "Yard.Gate.Locks":{{"class":"Yard.Gate","fullname":"Yard.Gate.Locks","cause":null,
    "pooled":{{"n":50,"f":50,"flips":0,"order_flips":0,"upper":1.0,"verdict":"broken"}}}},
  "Yard.Fence.Holds":{{"class":"Yard.Fence","cause":null,
    "pooled":{{"n":900,"f":0,"flips":0,"order_flips":0,"upper":0.004,"verdict":"stable"}}}}
 }}}}}}}}"#
        )
    }

    #[test]
    fn a_file_reads_as_three_rows_worst_first_with_the_columns_a_row_draws() {
        let f = parse(&fixture(NOW)).unwrap();
        let r = f.repo("org/YARD").unwrap();
        let names: Vec<_> = r.cases.iter().map(|c| c.case.as_str()).collect();
        assert_eq!(
            names,
            ["Yard.Gate.Locks", "Yard.Gate.Opens", "Yard.Fence.Holds"]
        );
        let flaky = &r.cases[1];
        assert_eq!(
            (
                flaky.verdict.as_str(),
                flaky.fails.text(),
                flaky.bound.text()
            ),
            ("flaky", "9/400", "4.1%")
        );
        // an order flip is the count with an o after it
        assert_eq!((flaky.flips.text(), flaky.flip_count), ("3o", 3));
        assert_eq!(flaky.cause_id, "clock");
        assert_eq!(flaky.pattern_keys, ["wait", "clock"]);
        // a case with no fullname keeps its key, and none has a cause when the score has none
        assert_eq!(r.cases[2].case, "Yard.Fence.Holds");
        assert_eq!(r.cases[0].cause_id, "");
        let w = r.window.as_ref().unwrap();
        assert!(w.over);
        assert_eq!(
            w.says(),
            "gate false-red, 7 days: 22 of 1,015 (2.2%)  budget 0.5%"
        );
    }

    #[test]
    fn the_table_opens_on_the_flaky_and_broken_and_filters_by_verdict_and_pattern() {
        let f = parse(&fixture(NOW)).unwrap();
        let rows = &f.repos["Org/yard"].cases;
        let n = |q: &str, st: &str| View::new::<Entry>(q, st, "", "").apply(rows).len();
        assert_eq!(n("", "flagged"), 2);
        assert_eq!(n("", "stable"), 1);
        assert_eq!(n("", "all"), 3);
        // a pattern matches one at a time, so `wait` finds the case that also has `clock`
        assert_eq!(n("patterns:wait", "all"), 1);
        assert_eq!(n("verdict:broken", "all"), 1);
        assert_eq!(Entry::COLUMNS.len(), 7);
    }

    #[test]
    fn a_stale_file_says_so_and_a_fresh_one_does_not() {
        let stale = parse(&fixture(NOW - 40 * 3600)).unwrap();
        let line = stale.stale(NOW).unwrap();
        assert!(
            line.starts_with("flake.json is 40 h old (over 36 h)"),
            "{line}"
        );
        assert_eq!(parse(&fixture(NOW - 3600)).unwrap().stale(NOW), None);
    }

    #[test]
    fn a_malformed_file_is_the_parse_error_and_a_missing_one_is_not_an_error() {
        let e = parse("{\"repos\": [").unwrap_err();
        assert!(e.starts_with("flake.json: "), "{e}");
        let dir = std::env::temp_dir().join(format!("flake-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("flake.json");
        let none = read(&p);
        assert!(none.missing && none.file.is_none() && none.error.is_none());
        std::fs::write(&p, "not json").unwrap();
        let bad = read(&p);
        assert!(bad.file.is_none() && bad.error.unwrap().text().starts_with("flake.json: "));
        std::fs::write(&p, fixture(NOW)).unwrap();
        let good = read(&p);
        assert_eq!(good.file.unwrap().repos["Org/yard"].cases.len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
