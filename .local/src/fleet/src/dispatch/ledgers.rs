//! Dispatch's small state files (queue.sh's parked_by and fill.rs's shortfall prune, plan P127;
//! fill.rs's shortfall stamp, P128): the park ledgers of one cause, and the floor shortfalls owed.

use std::path::Path;

/// The first `<key>=` line's value of a ledger, as `sed -n '/^key=/{s///p;q;}'` reads it.
pub(crate) fn ledger_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

/// parked_by: `<parked>\t<file>` of each ledger in `dir` whose why is `why`, oldest park first (a
/// ledger with no parked time first of all).
pub fn parked_by(dir: &Path, why: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(f64, String)> = rd
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let text = String::from_utf8_lossy(&std::fs::read(e.path()).ok()?).into_owned();
            (ledger_value(&text, "why") == Some(why)).then(|| {
                let parked = ledger_value(&text, "parked").unwrap_or("").to_string();
                let line = format!("{parked}\t{}", e.path().display());
                (lead_num(&parked), line)
            })
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(_, l)| l).collect()
}

/// sort -n's number of a field: its leading sign and digits, 0 for none.
fn lead_num(s: &str) -> f64 {
    let t = s.trim_start();
    let end = t
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && c == '-')))
        .map_or(t.len(), |(i, _)| i);
    t[..end].parse().unwrap_or(0.0)
}

/// The prune of the shortfall file (fill.rs floor_shortfall): the shortfall lines (`<project>\t...`) whose project is one of `keep`'s
/// space-separated words, as `index(" keep ", " " $1 " ")` keeps them.
pub fn shorts_keep(shorts: &str, keep: &str) -> String {
    let keep = format!(" {keep} ");
    shorts
        .lines()
        .filter(|l| keep.contains(&format!(" {} ", l.split('\t').next().unwrap_or(""))))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The file at `path` with only the stamps of `keep`'s projects left; no file is nothing to drop.
pub(super) fn keep_file(path: &Path, keep: &str) -> Result<(), String> {
    let Some(text) = fleet_store::store::read_or_set_aside(path).filter(|t| !t.is_empty()) else {
        return Ok(());
    };
    agent_core::files::replace(path, shorts_keep(&text, keep))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Stamp `project`'s shortfall in the file at `path`: false when it is stamped within the day (the
/// event is written once a day), true after the stamp. A stamp that cannot be written is said and
/// still true, as the event goes out with or without it.
pub(super) fn mark_file(path: &Path, project: &str, short: &str) -> bool {
    let Some(text) = fleet_store::store::read_or_set_aside(path) else {
        return true; // said by the read; the event goes out without its stamp
    };
    let Some(next) = shorts_mark(&text, project, short, fleet_base::clock::now()) else {
        return false;
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = agent_core::files::replace(path, &next) {
        fleet_base::call::say("fleet-dispatch", &format!("{}: {e}", path.display()));
    }
    true
}

/// awk's `a == b` and `a >= b` on two fields: numbers when both read as one, else strings.
fn awk_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(x), Ok(y)) => x.total_cmp(&y),
        _ => a.cmp(b),
    }
}

/// The shortfall stamp (fill.rs floor_shortfall): None when `project` already has a stamp of `short` within the day
/// before `now` (the event is written once a day while a shortfall lasts), else the stamps with
/// the project's own replaced by `<project>\t<short>\t<now>`.
pub fn shorts_mark(shorts: &str, project: &str, short: &str, now: i64) -> Option<String> {
    // mechanism: 86400, the day a day-window reader of the record (record_day, notes log --days 1) looks back
    let cut = (now - 86400).to_string();
    let field = |l: &str, i: usize| l.split('\t').nth(i).unwrap_or("").to_string();
    let marked = shorts.lines().any(|l| {
        field(l, 0) == project
            && awk_cmp(&field(l, 1), short).is_eq()
            && awk_cmp(&field(l, 2), &cut).is_ge()
    });
    (!marked).then(|| {
        let mut out: String = shorts
            .lines()
            .filter(|l| field(l, 0) != project)
            .map(|l| format!("{l}\n"))
            .collect();
        out.push_str(&format!("{project}\t{short}\t{now}\n"));
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parked_by_lists_one_causes_ledgers_oldest_first() {
        let d = std::env::temp_dir().join(format!("fleet-parked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (n, body) in [
            ("a", "why=pr\nparked=300\n"),
            ("b", "parked=20\nwhy=pr\nwhy=budget\n"),
            ("c", "why=human\nparked=1\n"),
            (".d", "why=pr\nparked=5\n"),
        ] {
            std::fs::write(d.join(n), body).unwrap();
        }
        let p = |n: &str| d.join(n).display().to_string();
        assert_eq!(
            parked_by(&d, "pr"),
            vec![format!("20\t{}", p("b")), format!("300\t{}", p("a"))]
        );
        // NEGATIVE CONTROL: a cause no ledger has lists none, and a missing dir is no error
        assert!(parked_by(&d, "budget").is_empty());
        assert!(parked_by(&d.join("gone"), "pr").is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_shortfall_file_is_stamped_through_a_missing_directory_and_pruned() {
        let s = fleet_base::test_util::Scratch::new("shorts-file");
        let f = s.0.join("a").join("floor-shorts.tsv");
        assert!(mark_file(&f, "alpha", "2"));
        assert!(mark_file(&f, "beta", "1"));
        // NEGATIVE CONTROL: the same shortfall inside the day is not stamped again
        assert!(!mark_file(&f, "alpha", "2"));
        keep_file(&f, " beta").unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.starts_with("beta\t1\t") && !text.contains("alpha"));
    }

    #[test]
    fn a_shortfall_file_it_cannot_read_is_set_aside_and_the_shortfall_still_said() {
        let s = fleet_base::test_util::Scratch::new("shorts-bad");
        let f = s.0.join("floor-shorts.tsv");
        let bad = b"alpha\t2\t100\n\xff\n";
        std::fs::write(&f, bad).unwrap();
        assert!(mark_file(&f, "beta", "1"));
        assert!(std::fs::read_to_string(&f)
            .unwrap()
            .starts_with("beta\t1\t"));
        let aside: Vec<_> = std::fs::read_dir(&s.0)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".floor-shorts.tsv.unreadable-")
            })
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read(aside[0].path()).unwrap(), bad);
    }

    #[test]
    fn shorts_keep_keeps_only_the_named_projects() {
        let s = "alpha\t2\t100\nbeta\t1\t100\nalph\t3\t100\n";
        assert_eq!(shorts_keep(s, " alpha gamma"), "alpha\t2\t100\n");
        // NEGATIVE CONTROL: no project named keeps none
        assert_eq!(shorts_keep(s, ""), "");
    }

    #[test]
    fn shorts_mark_stamps_a_shortfall_once_a_day() {
        let s = "alpha\t2\t100000\nbeta\t1\t100\n";
        assert_eq!(shorts_mark(s, "alpha", "2", 150_000), None);
        assert_eq!(shorts_mark(s, "alpha", "2.0", 150_000), None);
        // NEGATIVE CONTROL: another count, a day-old stamp or no stamp each write one
        assert_eq!(
            shorts_mark(s, "alpha", "3", 150_000).as_deref(),
            Some("beta\t1\t100\nalpha\t3\t150000\n")
        );
        assert_eq!(
            shorts_mark(s, "alpha", "2", 186_401).as_deref(),
            Some("beta\t1\t100\nalpha\t2\t186401\n")
        );
        assert_eq!(
            shorts_mark("", "gamma", "1", 5).as_deref(),
            Some("gamma\t1\t5\n")
        );
    }
}
