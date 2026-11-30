//! What reads `flake.json` to act on it, for Sentinel's watches and the flip filer. Neither
//! recomputes a number: the false-red window and its `over` come from `flake::Score`, the flips
//! from each case's `flipped`.
//!
//! - `check` (`hub-cases check false-red|stale`): exit 0 when the file is fresh and under budget,
//!   else the problems, one a line, which Sentinel's `flake-false-red` and `flake-json-stale`
//!   watches read.
//! - `flips` (`hub-cases flips`, after each score): one fix row per case that flipped on a commit
//!   the filer has not seen, unless the repo's quarantine holds the case. The commits seen are kept
//!   in `flake-flips.json` beside `flake.json` (`$HUB_FLAKE_FLIPS` moves it), so a flip files once
//!   whatever the later scores say. With no such file the first pass only records every flip there
//!   is and files none, so the 1 000 flips already in the ledger are not 1 000 rows. A flip whose
//!   failing run is older than `FRESH_SECS` is recorded and not filed: a back-fill reads old runs,
//!   and they are not new.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::flake::Flip;
use crate::flake_read::{File, Reading};
use crate::quarantine::Lane;

/// A flip is new when its failing run started this recently. Provisional: the ingest reads the last
/// 3 days of runs, so 7 leaves a weekend of misses; revisit when a fresh flip goes unfiled.
pub const FRESH_SECS: i64 = 7 * 86_400;
/// The most rows one pass files; the rest stay unseen and the next pass files them.
pub const MAX_ROWS: usize = 5;
/// The cases a false-red problem names: the ones that flipped most.
pub const TOP_FLIPPERS: usize = 5;

/// Where the filer keeps the flips it has seen.
pub fn seen_path() -> PathBuf {
    agent_core::paths::env_path("HUB_FLAKE_FLIPS")
        .unwrap_or_else(|| agent_core::paths::state_home().join("ci/flake-flips.json"))
}

/// The gate false-red windows that are over their budget, each naming the cases that flipped most.
pub fn false_red_problems(f: &File) -> Vec<String> {
    let mut out = vec![];
    for (name, r) in &f.repos {
        let Some(w) = r.window.as_ref().filter(|w| w.over) else {
            continue;
        };
        let mut top: Vec<_> = r.cases.iter().filter(|c| c.flip_count > 0).collect();
        top.sort_by(|a, b| b.flip_count.cmp(&a.flip_count).then(a.case.cmp(&b.case)));
        let names: Vec<String> = top
            .iter()
            .take(TOP_FLIPPERS)
            .map(|c| format!("{} ({} flips)", c.case, c.flip_count))
            .collect();
        out.push(format!(
            "{name}: {}; top flippers: {}",
            w.says(),
            if names.is_empty() {
                "none in the ledger".to_string()
            } else {
                names.join(", ")
            }
        ));
    }
    out
}

/// Why `flake.json` cannot be trusted: absent, unparseable, or not refreshed for `FLAKE_STALE_SECS`.
pub fn stale_problems(r: &Reading, now: i64) -> Vec<String> {
    if let Some(e) = &r.error {
        return vec![e.clone()];
    }
    match &r.file {
        None => vec!["flake.json is missing: hub-cases score has not written it".into()],
        Some(f) => f.stale(now).into_iter().collect(),
    }
}

/// The commits whose flips were filed or passed over, as `repo<TAB>case<TAB>sha`.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Seen {
    pub flips: BTreeSet<String>,
}

fn key(repo: &str, case: &str, sha: &str) -> String {
    format!("{repo}\t{case}\t{sha}")
}

impl Seen {
    /// The record at `path`, and whether there was none (the first pass).
    pub fn load(path: &Path) -> Result<(Seen, bool), String> {
        match std::fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t)
                .map(|s| (s, false))
                .map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Seen::default(), true)),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let doc = serde_json::to_value(self).map_err(|e| e.to_string())?;
        crate::flake::write_json(path, &doc)
    }
}

/// One fix row to file: a case with flips the filer has not seen.
#[derive(Debug, PartialEq)]
pub struct Filing {
    pub repo: String,
    pub case: String,
    pub flips: Vec<Flip>,
    /// The seen keys of every flip of the case this row covers.
    pub keys: Vec<String>,
    pub fails: String,
    pub bound: String,
    pub cause: String,
}

impl Filing {
    /// The row's text: `fix(ci): flake: <case> flipped on <sha>`.
    pub fn title(&self) -> String {
        let sha = self
            .flips
            .first()
            .map_or("", |f| f.sha.get(..7).unwrap_or(&f.sha));
        format!(
            "fix(ci): flake: {} flipped on {sha}",
            crate::text::cap(&self.case, 80)
        )
    }

    /// The evidence under the row: the case, each flipping commit with the run that failed, and
    /// the score's counts.
    pub fn details(&self) -> Vec<String> {
        let mut d = vec![format!("{}: {}", self.repo, self.case)];
        for f in &self.flips {
            d.push(format!(
                "flipped on {} (a pass and a fail on one commit), failing run https://github.com/{}/actions/runs/{}",
                f.sha, self.repo, f.run
            ));
        }
        d.push(format!(
            "fails {}, 95% bound {}, cause {}; not in the repo's quarantine (hub-cases score, flake.json)",
            self.fails,
            self.bound,
            if self.cause.is_empty() { "-" } else { &self.cause }
        ));
        d
    }
}

/// What a pass decided: the rows to file, and the flips to record without one (the first pass's,
/// old ones and quarantined cases').
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub file: Vec<Filing>,
    pub record: Vec<String>,
}

/// The quarantined case names of `repo` (a test past its end is red again, so it is not held).
pub fn held<'a>(lanes: &'a [Lane], repo: &str) -> HashSet<&'a str> {
    lanes
        .iter()
        .filter(|l| l.repo.eq_ignore_ascii_case(repo))
        .flat_map(|l| l.held())
        .collect()
}

/// The rows to file for the flips `seen` lacks. `first` is the pass with no record: it only
/// records. A filing's `keys` are recorded once its row is filed (or found to exist), so a row the
/// board refuses is tried again by the next pass.
pub fn plan(f: &File, lanes: &[Lane], seen: &Seen, first: bool, now: i64) -> Plan {
    let mut out = Plan::default();
    for (repo, r) in &f.repos {
        let held = held(lanes, repo);
        for c in &r.cases {
            let fresh: Vec<&Flip> = c
                .flipped
                .iter()
                .filter(|fl| !seen.flips.contains(&key(repo, &c.case, &fl.sha)))
                .collect();
            if fresh.is_empty() {
                continue;
            }
            let keys: Vec<String> = fresh.iter().map(|fl| key(repo, &c.case, &fl.sha)).collect();
            let new: Vec<Flip> = fresh
                .iter()
                .filter(|fl| now - fl.at <= FRESH_SECS)
                .map(|fl| (*fl).clone())
                .collect();
            let files = !first && !new.is_empty() && !held.contains(c.case.as_str());
            if !files {
                out.record.extend(keys);
            } else if out.file.len() < MAX_ROWS {
                out.file.push(Filing {
                    repo: repo.clone(),
                    case: c.case.clone(),
                    flips: new,
                    keys,
                    fails: c.fails.clone(),
                    bound: c.bound.clone(),
                    cause: c.cause.clone(),
                });
            }
        }
    }
    out
}

/// What the board said to a row.
#[derive(Debug, PartialEq)]
pub enum Filed {
    /// Written, or an open row already says it (`notes ptask add` exit 3).
    Done,
    /// Refused or failed: not recorded, so the next pass tries again.
    Refused(String),
}

/// What one pass did.
#[derive(Debug, Default, PartialEq)]
pub struct Pass {
    pub filed: usize,
    pub recorded: usize,
    pub held_back: usize,
    pub refused: Option<String>,
}

impl Pass {
    pub fn says(&self) -> String {
        let mut s = format!(
            "flips: {} row(s) filed, {} flip(s) recorded without one",
            self.filed, self.recorded
        );
        if self.held_back > 0 {
            s += &format!(", {} more held for the next pass", self.held_back);
        }
        if let Some(r) = &self.refused {
            s += &format!("; stopped: {r}");
        }
        s
    }
}

/// One pass: plan from `f`, record, file each row through `file`, save the record. A refusal
/// stops the pass, since the daily cap or a broken `notes` would refuse the rest too.
pub fn run(
    f: &File,
    lanes: &[Lane],
    seen_file: &Path,
    now: i64,
    file: &mut dyn FnMut(&Filing) -> Filed,
) -> Result<Pass, String> {
    let (mut seen, first) = Seen::load(seen_file)?;
    let p = plan(f, lanes, &seen, first, now);
    let mut pass = Pass {
        recorded: p.record.len(),
        ..Pass::default()
    };
    seen.flips.extend(p.record);
    let total = p.file.len();
    for (i, filing) in p.file.iter().enumerate() {
        match file(filing) {
            Filed::Done => {
                seen.flips.extend(filing.keys.iter().cloned());
                pass.filed += 1;
            }
            Filed::Refused(why) => {
                pass.refused = Some(why);
                pass.held_back = total - i;
                break;
            }
        }
    }
    seen.save(seen_file)?;
    Ok(pass)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flake_read::{parse, tests::fixture};

    const NOW: i64 = 1_796_000_000;

    fn lanes(held: &[&str]) -> Vec<Lane> {
        let tests: Vec<String> = held
            .iter()
            .map(|t| format!(r#"{{"test":"{t}","days_left":5,"row":"ucp-1"}}"#))
            .collect();
        crate::quarantine::parse(&format!(
            r#"{{"repos":[{{"repo":"org/YARD","report":{{"entries":1,"tests":[{}]}}}}]}}"#,
            tests.join(",")
        ))
        .unwrap()
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flake-watch-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A pass over `fixture` that counts the rows it is asked to file.
    fn pass(f: &File, held: &[&str], seen: &Path, now: i64) -> (Pass, Vec<String>) {
        let mut titles = vec![];
        let p = run(f, &lanes(held), seen, now, &mut |r| {
            titles.push(r.title());
            Filed::Done
        })
        .unwrap();
        (p, titles)
    }

    #[test]
    fn a_window_over_its_budget_is_a_problem_naming_its_top_flippers() {
        let f = parse(&fixture(NOW)).unwrap();
        let p = false_red_problems(&f);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with("Org/yard: gate false-red, 7 days: 22 of 1,015 (2.2%)  budget 0.5%"),
            "{}",
            p[0]
        );
        assert!(
            p[0].ends_with("top flippers: Yard.Gate.Opens (3 flips)"),
            "{}",
            p[0]
        );
        // under budget, or with no window scored yet, is clean
        let ok = fixture(NOW).replace(r#""over":true"#, r#""over":false"#);
        assert!(false_red_problems(&parse(&ok).unwrap()).is_empty());
        let none = fixture(NOW).replace("false_red_window", "unscored");
        assert!(false_red_problems(&parse(&none).unwrap()).is_empty());
    }

    #[test]
    fn a_file_over_36_hours_old_trips_the_stale_check_and_a_fresh_one_does_not() {
        let read = |gen: i64| Reading {
            file: Some(std::sync::Arc::new(parse(&fixture(gen)).unwrap())),
            ..Default::default()
        };
        let old = stale_problems(&read(NOW - 40 * 3600), NOW);
        assert_eq!(old.len(), 1);
        assert!(old[0].starts_with("flake.json is 40 h old"), "{old:?}");
        assert!(stale_problems(&read(NOW - 3600), NOW).is_empty());
        // a file that cannot be read, or is not there, is a problem too
        let bad = Reading {
            error: Some("flake.json: expected value".into()),
            ..Default::default()
        };
        assert_eq!(stale_problems(&bad, NOW), ["flake.json: expected value"]);
        let gone = Reading {
            missing: true,
            ..Default::default()
        };
        assert!(stale_problems(&gone, NOW)[0].contains("missing"));
    }

    #[test]
    fn a_new_flip_files_one_row_a_repeat_files_none_and_the_first_pass_only_records() {
        let f = parse(&fixture(NOW)).unwrap();
        let d = dir("once");
        let seen = d.join("flake-flips.json");
        // no record: the flips already in the ledger are recorded, not filed
        let (p, t) = pass(&f, &[], &seen, NOW);
        assert_eq!((p.filed, p.recorded, t.len()), (0, 1, 0));
        // the same flip again, with the record in place
        let (p, t) = pass(&f, &[], &seen, NOW);
        assert_eq!((p.filed, p.recorded, t.len()), (0, 0, 0));
        // a new flip on the case files exactly one row, once
        let more = fixture(NOW).replace(
            r#"[{"sha":"aaaaaaa1111","run":11,"at":1796000000}]"#,
            r#"[{"sha":"aaaaaaa1111","run":11,"at":1796000000},{"sha":"bbbbbbb2222","run":12,"at":1796000100}]"#,
        );
        let g = parse(&more).unwrap();
        let (p, t) = pass(&g, &[], &seen, NOW + 200);
        assert_eq!((p.filed, t.len()), (1, 1));
        assert_eq!(t[0], "fix(ci): flake: Yard.Gate.Opens flipped on bbbbbbb");
        let (p, t) = pass(&g, &[], &seen, NOW + 300);
        assert_eq!((p.filed, p.recorded, t.len()), (0, 0, 0));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_flip_on_a_quarantined_case_files_nothing_and_is_not_filed_when_it_leaves() {
        let f = parse(&fixture(NOW)).unwrap();
        let d = dir("held");
        let seen = d.join("flake-flips.json");
        std::fs::write(&seen, r#"{"flips":[]}"#).unwrap();
        let (p, t) = pass(&f, &["Yard.Gate.Opens"], &seen, NOW);
        assert_eq!((p.filed, p.recorded, t.len()), (0, 1, 0));
        // the quarantine ending later does not file the flip it already passed over
        let (p, _) = pass(&f, &[], &seen, NOW + 86_400);
        assert_eq!((p.filed, p.recorded), (0, 0));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_old_flip_is_recorded_not_filed_and_a_refusal_is_tried_again() {
        let f = parse(&fixture(NOW)).unwrap();
        let d = dir("old");
        let seen = d.join("flake-flips.json");
        std::fs::write(&seen, r#"{"flips":[]}"#).unwrap();
        let (p, t) = pass(&f, &[], &seen, NOW + FRESH_SECS + 1);
        assert_eq!((p.filed, p.recorded, t.len()), (0, 1, 0));
        std::fs::write(&seen, r#"{"flips":[]}"#).unwrap();
        let refuse = run(&f, &lanes(&[]), &seen, NOW, &mut |_| {
            Filed::Refused("daily cap".into())
        })
        .unwrap();
        assert_eq!((refuse.filed, refuse.held_back), (0, 1));
        assert!(refuse.says().contains("stopped: daily cap"));
        // the refused row's flip is not recorded: the next pass files it
        let (p, t) = pass(&f, &[], &seen, NOW);
        assert_eq!((p.filed, t.len()), (1, 1));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_pass_files_at_most_max_rows_and_the_rest_wait() {
        let mut cases = String::new();
        for i in 0..8 {
            cases += &format!(
                r#""T{i}":{{"fullname":"T{i}","pooled":{{"n":9,"f":1,"flips":1,"upper":0.3,"verdict":"flaky"}},
                   "flipped":[{{"sha":"s{i}000000","run":{i},"at":{NOW}}}]}},"#
            );
        }
        let text = format!(
            r#"{{"generated_at":{NOW},"repos":{{"Org/yard":{{"cases":{{{}}}}}}}}}"#,
            cases.trim_end_matches(',')
        );
        let f = parse(&text).unwrap();
        let d = dir("cap");
        let seen = d.join("flake-flips.json");
        std::fs::write(&seen, r#"{"flips":[]}"#).unwrap();
        let (p, _) = pass(&f, &[], &seen, NOW);
        assert_eq!(p.filed, MAX_ROWS);
        let (p, _) = pass(&f, &[], &seen, NOW);
        assert_eq!(p.filed, 8 - MAX_ROWS);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
