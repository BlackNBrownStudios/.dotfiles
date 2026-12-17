//! What reads `flake.json` to act on it: Sentinel's watches. Nothing here recomputes a number: the
//! false-red window and its `over` come from `flake::Score`.
//!
//! - `check` (`hub-cases check false-red|stale`): exit 0 when the file is fresh and under budget,
//!   else the problems, one a line, which Sentinel's `flake-false-red` and `flake-json-stale`
//!   watches read. No single flaky case gets a row of its own (2026-12-07): a trip of
//!   `flake-false-red` files the one row for its repo, through Sentinel's `row:` on the watch
//!   (`~/.agent/watches/flake-false-red.yaml`), and that row's work is the cause and quarantine
//!   pass the watch's `action:` names.

use crate::flake_read::{File, Reading};

/// The cases a false-red problem names: the ones that flipped most.
pub const TOP_FLIPPERS: usize = 5;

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
