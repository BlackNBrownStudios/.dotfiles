//! What reads `flake.json` to act on it: Sentinel's watches. Nothing here recomputes a number: the
//! false-red window and its `over` come from `flake::Score`.
//!
//! - `check` (`hub-cases check false-red|stale`): exit 0 when the file is fresh and under budget,
//!   else the problems, one a line, which Sentinel's `flake-false-red` and `flake-json-stale`
//!   watches read. No single flaky case gets a row of its own: a trip of
//!   `flake-false-red` files the one row for its repo, through Sentinel's `row:` on the watch
//!   (`~/.agent/watches/flake-false-red.yaml`), and that row's work is the cause and quarantine
//!   pass the watch's `action:` names.

use std::collections::BTreeMap;

use crate::flake_read::{File, Reading};

/// The gate false-red windows that are over their budget: a line a repo, then one for each class
/// that went red in its false-red runs, by name, with how many and the newest run.
///
/// Each line leads with `RED `, so a watch quarantine compares them one by one, every number
/// dropped (fleet's `bench::watch::uncovered`): a new run of a covered class, or a class that left
/// the window, stays covered, and a class the quarantine was not taken on does not.
pub fn false_red_problems(f: &File) -> Vec<String> {
    let mut out = vec![];
    for (name, r) in &f.repos {
        let Some(w) = r.window.as_ref().filter(|w| w.over) else {
            continue;
        };
        // plain digits, not `Window::says`: a grouped `1,015` is two numbers to the quarantine's key
        out.push(format!(
            "RED {name}: gate false-red over budget: {} of {} runs in {} days ({:.1}%, budget {:.1}%)",
            w.false_red,
            w.runs,
            w.days,
            100.0 * w.rate,
            100.0 * w.budget
        ));
        // the runs are oldest first, so the last one seen is the newest
        let mut classes: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for run in &w.false_red_runs {
            for class in &run.classes {
                let c = classes.entry(class).or_default();
                *c = (c.0 + 1, run.run);
            }
        }
        for (class, (n, newest)) in classes {
            out.push(format!(
                "RED {name}: false red in {class}{}: runs {n}, newest {newest}",
                digit_mark(class)
            ));
        }
    }
    out
}

/// The digits of `class` as letters (0 is g, 9 is p), ` [i]` for `part2.bats`; empty with no digit.
/// The quarantine's key drops every number, so without it `part3.bats` would read as covered by a
/// quarantine taken on `part2.bats`. No letter is a hex digit, which the key drops too.
fn digit_mark(class: &str) -> String {
    let mark: String = class
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|d| char::from(d - b'0' + b'g'))
        .collect();
    if mark.is_empty() {
        mark
    } else {
        format!(" [{mark}]")
    }
}

/// Why `flake.json` cannot be trusted: absent, unparseable, or not refreshed for `FLAKE_STALE_SECS`.
pub fn stale_problems(r: &Reading, now: i64) -> Vec<String> {
    if let Some(e) = &r.error {
        return vec![e.full().to_string()];
    }
    match &r.file {
        None => vec!["flake.json is missing: hub-cases score has not written it".into()],
        Some(f) => f.stale(now).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flake_read::{parse, tests::fixture};

    const NOW: i64 = 1_796_000_000;

    /// The fixture with its window's false-red runs: each a run id and its red classes.
    fn with_runs(runs: &[(u64, &[&str])]) -> String {
        let runs: Vec<_> = runs
            .iter()
            .map(|(run, classes)| serde_json::json!({"run": run, "classes": classes}))
            .collect();
        let runs = serde_json::Value::from(runs);
        let over = r#""over":true"#;
        let text = fixture(NOW).replace(over, &format!(r#"{over},"false_red_runs":{runs}"#));
        assert!(text.contains("false_red_runs"));
        text
    }

    fn problems(text: &str) -> Vec<String> {
        false_red_problems(&parse(text).unwrap())
    }

    #[test]
    fn a_window_over_its_budget_names_each_class_of_its_false_red_runs() {
        let text = with_runs(&[
            (20123456701, &["PlayMode/Yard.Gate", "EditMode/Yard.Fence"]),
            (20123456702, &["PlayMode/Yard.Gate"]),
        ]);
        let rate = "RED Org/yard: gate false-red over budget: 22 of 1015 runs in 7 days (2.2%, budget 0.5%)";
        assert_eq!(
            problems(&text),
            [
                rate,
                "RED Org/yard: false red in EditMode/Yard.Fence: runs 1, newest 20123456701",
                "RED Org/yard: false red in PlayMode/Yard.Gate: runs 2, newest 20123456702",
            ]
        );
        // a file from before the runs were named still says the rate
        assert_eq!(problems(&fixture(NOW)), [rate]);
        // under budget, or with no window scored yet, is clean
        let ok = text.replace(r#""over":true"#, r#""over":false"#);
        assert!(problems(&ok).is_empty());
        let none = text.replace("false_red_window", "unscored");
        assert!(problems(&none).is_empty());
    }

    #[test]
    fn a_quarantine_covers_a_rerank_and_a_new_run_but_not_a_new_class() {
        let d = std::env::temp_dir().join(format!("hub-flake-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dir = d.display().to_string();
        let taken = with_runs(&[(20123456701, &["P/A", "P/B"])]);
        std::fs::write(d.join("w.quarantine.covers"), problems(&taken).join("\n")).unwrap();
        // the quarantine's own compare, over what the check prints now
        let uncovered = |text: &str| {
            std::fs::write(d.join("w.out"), problems(text).join("\n")).unwrap();
            fleet_tools::bench::watch::uncovered(&dir, &dir, "w")
        };
        // another case flips most now
        let reranked = taken.replace(r#""flips":0"#, r#""flips":900"#);
        assert_ne!(reranked, taken);
        assert!(uncovered(&reranked).is_empty());
        // a newer false red of a covered class, over a window whose run count lost its thousands
        let newer = with_runs(&[(20123456701, &["P/A", "P/B"]), (20123456799, &["P/A"])])
            .replace(r#""runs":1015"#, r#""runs":354"#);
        assert!(uncovered(&newer).is_empty());
        // a covered class whose false red left the window
        assert!(uncovered(&with_runs(&[(20123456701, &["P/B"])])).is_empty());
        // negative control: a class the quarantine was not taken on
        let other = with_runs(&[(20123456701, &["P/A", "P/C"])]);
        assert_eq!(
            uncovered(&other),
            ["RED Org/yard: false red in P/C: runs 1, newest 20123456701"]
        );
        // nor one whose name differs from a covered class in a number alone
        let part = |class: &str| with_runs(&[(20123456701, &[class])]);
        let covers = problems(&part("P/part2.bats")).join("\n");
        std::fs::write(d.join("w.quarantine.covers"), covers).unwrap();
        assert!(uncovered(&part("P/part2.bats")).is_empty());
        assert_eq!(
            uncovered(&part("P/part3.bats")),
            ["RED Org/yard: false red in P/part3.bats [j]: runs 1, newest 20123456701"]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_over_36_hours_old_trips_the_stale_check_and_a_fresh_one_does_not() {
        let read = |generated: i64| Reading {
            file: Some(std::sync::Arc::new(parse(&fixture(generated)).unwrap())),
            ..Default::default()
        };
        let old = stale_problems(&read(NOW - 40 * 3600), NOW);
        assert_eq!(old.len(), 1);
        assert!(old[0].starts_with("flake.json is 40 h old"), "{old:?}");
        assert!(stale_problems(&read(NOW - 3600), NOW).is_empty());
        // a file that cannot be read, or is not there, is a problem too
        let bad = Reading {
            error: Some(crate::display::Shown::note("flake.json: expected value")),
            ..Default::default()
        };
        assert_eq!(stale_problems(&bad, NOW), ["flake.json: expected value"]);
        let gone = Reading {
            missing: true,
            ..Default::default()
        };
        assert!(stale_problems(&gone, NOW)[0].contains("missing"));
    }
}
