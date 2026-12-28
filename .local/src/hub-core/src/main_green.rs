//! Whether a red main filed as a board row or queue item has gone green by another PR: `hub-cases
//! main-green`, which agent-queue asks for a hold on a `#why/red-main` row (fleet's queue/hold/redgreen.rs).
//! A landing waited 20 hours on a red row nobody worked, whose test another PR had fixed (ar-11365).
//!
//! The answer is read from main's own runs in the case ledger (a push, the schedule, a dispatch):
//! a merge queue run tests a PR merged with main, so its pass is not yet main's. A test file is green
//! when the newest such run that holds it passed it with no failure, and that run started after the red
//! was filed. A board row records only the day it was filed, so its filing is a span (`Filed`): a run
//! inside the span counts once the ledger shows the file red in that span before it.
//!
//! What came after the pass can take it back: a merge queue run that failed the file, a full run of
//! main (the schedule's) that holds no result of it, or a run that left no results at all (`lost`).
//! Each keeps the red until main's next pass. A case skipped on main leaves no row, so it is not seen:
//! a skip is a quarantine, with its own owner and expiry (`~/.local/src/docs/ci.md`).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use crate::cases::{self, Row};
use crate::red_main::{on_base, on_main, test_of};

/// How far back a run is looked for, hours. Main's whole suite runs every three hours, so a file no
/// run of a day holds is not in the suite, and a red with no run to judge it stays red.
const LOOK_BACK_HOURS: i64 = 24; // mechanism: bounds the read of a file the suite no longer holds, 8 periods of the schedule

/// When the red was filed, unix seconds: some time from `from` to `by`.
#[derive(Debug, Clone, Copy)]
pub struct Filed {
    pub from: i64,
    pub by: i64,
}

/// The run on main that passed a file.
#[derive(Debug, Clone, PartialEq)]
struct Pass {
    run: u64,
    started: i64,
    sha: String,
}

/// What the ledger says of the files asked: `Green` with the reason, or `Red` with why not.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Green(String),
    Red(String),
}

/// Whether one run passed `file`: None when it holds no result of it. A shard deadline's pseudo-test
/// is a failure here: the file did not finish.
fn passed(rows: &[Row], file: &str) -> Option<bool> {
    let mut seen = None;
    for r in rows.iter().filter(|r| test_of(r).0 == file) {
        match r.result.as_str() {
            "failed" => return Some(false),
            "passed" => seen = Some(true),
            _ => {}
        }
    }
    seen
}

/// What the runs read so far say of each file: the newest pass on main itself, and the newest failure.
#[derive(Default)]
struct Seen<'a> {
    pass: BTreeMap<&'a str, Pass>,
    fail: BTreeMap<&'a str, i64>,
}

impl<'a> Seen<'a> {
    /// Takes in the run `first` is a row of, which passed `file` or did not. The answer is the run when
    /// it is main's newest of the file and failed it: the red stands.
    fn take(&mut self, first: &Row, base: &str, file: &'a str, ok: bool) -> Option<u64> {
        let main = on_main(first, base);
        if ok && main {
            self.pass.entry(file).or_insert_with(|| Pass {
                run: first.run,
                started: first.started,
                sha: first.sha.clone(),
            });
        }
        if ok {
            return None;
        }
        if main && !self.pass.contains_key(file) {
            return Some(first.run);
        }
        let last = self.fail.entry(file).or_insert(first.started);
        *last = (*last).max(first.started);
        None
    }

    /// The pass that ends the red on `file`: the newest run's, with no failure since, when it started
    /// after the filing span, or after a failure seen in it.
    fn green(&self, filed: Filed, file: &str) -> Option<&Pass> {
        let fail = self.fail.get(file);
        self.pass.get(file).filter(|p| match fail {
            Some(f) if *f >= p.started => false,
            _ if p.started >= filed.by => true,
            Some(f) => *f >= filed.from,
            None => false,
        })
    }
}

/// The verdict on `files` from `runs`, the rows of one run each, newest first, and `lost`, the newest
/// run that left no results. Stops reading at the first run that decides it.
pub fn verdict(
    runs: impl Iterator<Item = Result<Vec<Row>, String>>,
    lost: Option<u64>,
    base: &str,
    filed: Filed,
    files: &[String],
) -> Result<Verdict, String> {
    let mut seen = Seen::default();
    for rows in runs {
        let rows = rows?;
        let Some(first) = rows.first().filter(|r| on_base(r, base)) else {
            continue;
        };
        for file in files {
            let Some(ok) = passed(&rows, file) else {
                // The schedule runs the whole suite; a push or a dispatch may run a part of it.
                if first.event == "schedule" && !seen.pass.contains_key(file.as_str()) {
                    return Ok(Verdict::Red(format!(
                        "{file} has no result in {base}'s newest full run, {}",
                        first.run
                    )));
                }
                continue;
            };
            if let Some(run) = seen.take(first, base, file, ok) {
                return Ok(Verdict::Red(format!(
                    "{file} failed on {base}'s newest run of it, {run}"
                )));
            }
        }
        if files.iter().all(|f| seen.green(filed, f).is_some()) {
            break;
        }
    }
    let mut said = Vec::new();
    for file in files {
        let Some(p) = seen.green(filed, file) else {
            return Ok(Verdict::Red(format!(
                "{file}: no run of {base} since the red was filed, or since its last failure, passed it"
            )));
        };
        if let Some(lost) = lost.filter(|l| *l > p.run) {
            return Ok(Verdict::Red(format!(
                "{file} passed on {base}'s run {}, but the later run {lost} left no results",
                p.run
            )));
        }
        let sha = p.sha.get(..8).unwrap_or(&p.sha);
        said.push(format!(
            "{file} passes on {base} since run {} ({sha})",
            p.run
        ));
    }
    Ok(if said.is_empty() {
        Verdict::Red("no test file named".into())
    } else {
        Verdict::Green(said.join("; "))
    })
}

/// The rows of the ledger file at `path` when `keep` takes its first row, else none: a run's rows
/// share its event and branch, and most files are pull request runs no one asked for.
fn read_when(path: &Path, keep: impl Fn(&Row) -> bool) -> Result<Vec<Row>, String> {
    let mut child = Command::new("gzip")
        .arg("-dc")
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("gzip: {e}"))?;
    let mut out = BufReader::new(child.stdout.take().ok_or("gzip: no stdout")?);
    let mut rows = Vec::new();
    let mut line = Vec::new();
    let read = loop {
        line.clear();
        match out.read_until(b'\n', &mut line) {
            Err(e) => break Err(e),
            Ok(0) => break Ok(()),
            Ok(_) => {}
        }
        let Some(row) = Row::from_line(String::from_utf8_lossy(&line).trim_end_matches('\n'))
        else {
            continue;
        };
        if rows.is_empty() && !keep(&row) {
            // The rest is not wanted: end gzip rather than unpack it.
            let _ = child.kill();
            let _ = child.wait();
            return Ok(rows);
        }
        rows.push(row);
    };
    // Drained before the wait, so a gzip still writing is not left blocked on the pipe.
    let _ = out.read_to_end(&mut Vec::new());
    let status = child.wait().map_err(|e| format!("gzip: {e}"))?;
    read.map_err(|e| format!("{}: {e}", path.display()))?;
    if !status.success() {
        return Err(format!("{}: gzip could not read it", path.display()));
    }
    Ok(rows)
}

/// The run id and attempt of a ledger file's name, `<run>-<attempt>.tsv.gz`.
fn run_of(path: &Path) -> Option<(u64, u32)> {
    let name = path.file_name()?.to_str()?;
    let (run, attempt) = name.split_once('.')?.0.split_once('-')?;
    Some((run.parse().ok()?, attempt.parse().ok()?))
}

/// Those of the ledger's `files` that can hold a run started at or after `since`, newest run first: a
/// file is written once its run finished, so an older file holds only an older run.
fn newest_first(files: Vec<PathBuf>, since: i64) -> Vec<PathBuf> {
    let cut = SystemTime::UNIX_EPOCH + Duration::from_secs(since.max(0) as u64);
    let mut v: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| {
            std::fs::metadata(f)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t >= cut)
        })
        .collect();
    v.sort_by_key(|f| std::cmp::Reverse(run_of(f)));
    v
}

/// The verdict on `files` from `repo`'s ledger as it stands at `now`.
pub fn ask(
    root: &Path,
    repo: &str,
    base: &str,
    filed: Filed,
    files: &[String],
    now: i64,
) -> Result<Verdict, String> {
    let since = filed.from.max(now - LOOK_BACK_HOURS * 3600);
    let lost = newest_first(cases::lost(root, repo), since)
        .first()
        .and_then(|f| run_of(f));
    let runs = newest_first(cases::files(root, repo), since)
        .into_iter()
        .map(|f| read_when(&f, |r| on_base(r, base)));
    verdict(runs, lost.map(|(run, _)| run), base, filed, files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "settings_registry.bats";
    /// Filed some time from 100 to 200.
    const DAY: Filed = Filed { from: 100, by: 200 };
    /// Filed at 100.
    const AT: Filed = Filed { from: 100, by: 100 };

    /// One run at `t` with one result a `(file, test, result)`.
    fn run(event: &str, t: i64, results: &[(&str, &str, &str)]) -> Vec<Row> {
        let branch = match event {
            "merge_group" => "gh-readonly-queue/main/pr-7-d72bc04c",
            "pull_request" => "agent-3-fix",
            _ => "main",
        };
        results
            .iter()
            .map(|(file, test, result)| Row {
                run: t as u64,
                attempt: 1,
                started: t,
                event: event.into(),
                branch: branch.into(),
                sha: "5e0ca85605181871".into(),
                class: format!("/work/tests/unit/{file}"),
                fullname: format!("/work/tests/unit/{file}.{test}"),
                result: (*result).into(),
                ..Row::default()
            })
            .collect()
    }

    fn one(event: &str, t: i64, result: &str) -> Vec<Row> {
        run(event, t, &[(FILE, "a", result)])
    }

    /// The verdict on FILE from `runs`, given oldest first.
    fn on(filed: Filed, runs: &[Vec<Row>]) -> Verdict {
        let newest = runs.iter().rev().cloned().map(Ok);
        verdict(newest, None, "main", filed, &[FILE.to_string()]).unwrap()
    }

    fn is_green(filed: Filed, runs: &[Vec<Row>]) -> bool {
        matches!(on(filed, runs), Verdict::Green(_))
    }

    #[test]
    fn a_pass_on_main_after_the_filing_is_green_and_names_its_run() {
        let runs = [
            one("schedule", 90, "failed"),
            one("schedule", 150, "passed"),
        ];
        assert_eq!(
            on(AT, &runs),
            Verdict::Green(format!("{FILE} passes on main since run 150 (5e0ca856)"))
        );
        assert!(is_green(AT, &[one("push", 150, "passed")]));
    }

    #[test]
    fn a_red_still_red_on_main_stays_red() {
        assert!(!is_green(AT, &[one("schedule", 150, "failed")]));
        // green once, then red again: the newest run decides
        let again = [
            one("schedule", 150, "passed"),
            one("schedule", 180, "failed"),
        ];
        assert!(!is_green(AT, &again));
        // one test of the file passes, another fails
        let part = run(
            "schedule",
            150,
            &[(FILE, "a", "passed"), (FILE, "b", "failed")],
        );
        assert!(!is_green(AT, &[part]));
        let cut = run(
            "schedule",
            150,
            &[
                (FILE, "a", "passed"),
                (FILE, "unfinished at the shard deadline", "failed"),
            ],
        );
        assert!(!is_green(AT, &[cut]));
    }

    #[test]
    fn a_pass_that_is_not_mains_or_is_older_than_the_filing_does_not_count() {
        assert!(!is_green(AT, &[one("schedule", 90, "passed")]));
        assert!(!is_green(AT, &[one("merge_group", 150, "passed")]));
        assert!(!is_green(AT, &[one("pull_request", 150, "passed")]));
        assert!(!is_green(
            AT,
            &[run("schedule", 150, &[("other.bats", "a", "passed")])]
        ));
        assert!(!is_green(
            AT,
            &[run("schedule", 150, &[(FILE, "a", "skipped")])]
        ));
        assert!(!is_green(AT, &[]));
    }

    #[test]
    fn a_red_filed_some_time_in_a_day_clears_on_a_pass_after_its_failure_or_after_the_day() {
        // nothing says the red was filed before the pass
        assert!(!is_green(DAY, &[one("schedule", 150, "passed")]));
        assert!(is_green(DAY, &[one("schedule", 200, "passed")]));
        // main, or a queue run, failed it in the day and main passed it later
        for event in ["schedule", "merge_group"] {
            let fixed = [one(event, 120, "failed"), one("schedule", 150, "passed")];
            assert!(is_green(DAY, &fixed), "{event}");
        }
        // the queue failed it after the pass, so the red may be the newer one
        let later = [
            one("schedule", 120, "failed"),
            one("schedule", 150, "passed"),
            one("merge_group", 160, "failed"),
        ];
        assert!(!is_green(DAY, &later));
        // a pull request's own failure is no sign of main's
        let own = [
            one("pull_request", 120, "failed"),
            one("schedule", 150, "passed"),
        ];
        assert!(!is_green(DAY, &own));
    }

    #[test]
    fn what_came_after_the_pass_can_take_it_back() {
        let pass = || one("schedule", 150, "passed");
        // the queue failed the file again, long after the filing: a flake, or a new break
        assert!(!is_green(AT, &[pass(), one("merge_group", 160, "failed")]));
        // main passed it again since
        let again = [
            pass(),
            one("merge_group", 160, "failed"),
            one("schedule", 180, "passed"),
        ];
        assert!(is_green(AT, &again));
        // main's next full run holds no result of it; a push's part of the suite says nothing
        let without = |event| run(event, 170, &[("other.bats", "a", "passed")]);
        assert!(!is_green(AT, &[pass(), without("schedule")]));
        assert!(is_green(AT, &[pass(), without("push")]));
        // a later run left no results
        let ask = |lost| {
            let runs = [Ok(pass())].into_iter();
            verdict(runs, lost, "main", AT, &[FILE.to_string()]).unwrap()
        };
        assert!(matches!(ask(Some(160)), Verdict::Red(w) if w.contains("run 160 left no results")));
        assert!(matches!(ask(Some(140)), Verdict::Green(_)));
    }

    #[test]
    fn a_run_marked_with_no_rows_is_read_from_the_ledger_as_lost() {
        let dir = std::env::temp_dir().join(format!("main-green-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = cases::repo_dir(&dir, "o/r");
        std::fs::create_dir_all(&repo).unwrap();
        let text: String = one("schedule", 150, "passed")
            .iter()
            .map(|r| r.to_line() + "\n")
            .collect();
        let plain = repo.join("150-1.tsv");
        std::fs::write(&plain, text).unwrap();
        assert!(Command::new("gzip").arg(&plain).status().unwrap().success());
        let ask = || ask(&dir, "o/r", "main", AT, &[FILE.to_string()], 200).unwrap();
        assert!(matches!(ask(), Verdict::Green(_)));
        std::fs::write(repo.join("140-1.none"), "no results artifact").unwrap();
        assert!(matches!(ask(), Verdict::Green(_)));
        std::fs::write(repo.join("160-1.none"), "no results artifact").unwrap();
        assert!(matches!(ask(), Verdict::Red(_)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_file_named_must_be_green() {
        let files = [FILE.to_string(), "b.bats".to_string()];
        let ask = |b: &str| {
            let r = run(
                "schedule",
                150,
                &[(FILE, "a", "passed"), ("b.bats", "a", b)],
            );
            verdict([Ok(r)].into_iter(), None, "main", AT, &files).unwrap()
        };
        assert!(
            matches!(ask("passed"), Verdict::Green(w) if w.contains("; b.bats passes on main"))
        );
        assert!(matches!(ask("failed"), Verdict::Red(_)));
        assert!(matches!(
            verdict(
                [Ok(one("schedule", 150, "passed"))].into_iter(),
                None,
                "main",
                AT,
                &[]
            )
            .unwrap(),
            Verdict::Red(_)
        ));
    }

    #[test]
    fn it_stops_reading_once_decided_and_an_unreadable_file_before_that_is_an_error() {
        let ask = |runs: Vec<Result<Vec<Row>, String>>| {
            verdict(runs.into_iter(), None, "main", AT, &[FILE.to_string()])
        };
        let good = || Ok(one("schedule", 150, "passed"));
        assert!(matches!(
            ask(vec![good(), Err("bad".into())]),
            Ok(Verdict::Green(_))
        ));
        assert_eq!(ask(vec![Err("bad".into()), good()]), Err("bad".into()));
    }

    #[test]
    fn a_ledger_file_is_read_whole_only_when_its_first_row_is_wanted() {
        let dir = std::env::temp_dir().join(format!("main-green-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rows = run(
            "schedule",
            150,
            &[(FILE, "a", "passed"), (FILE, "b", "passed")],
        );
        let text: String = rows.iter().map(|r| r.to_line() + "\n").collect();
        let plain = dir.join("99-1.tsv");
        std::fs::write(&plain, format!("# head\n{text}")).unwrap();
        assert!(Command::new("gzip").arg(&plain).status().unwrap().success());
        let gz = dir.join("99-1.tsv.gz");
        assert_eq!(read_when(&gz, |_| true).unwrap().len(), 2);
        assert!(read_when(&gz, |_| false).unwrap().is_empty());
        assert_eq!(run_of(&gz), Some((99, 1)));
        std::fs::write(dir.join("100-2.tsv.gz"), "not gzip").unwrap();
        assert!(read_when(&dir.join("100-2.tsv.gz"), |_| true).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
