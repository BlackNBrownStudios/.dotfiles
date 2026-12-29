//! `fleet-bench ledger`: how big the fleet is (the roster), how it reads now (the live counts) and
//! whether a gated count grew past its baseline. Every new need used to become a new runner, timer or
//! launch path, so the fleet grew while it was being consolidated. These are counts, never a grade:
//! `--check` holds the two that may only shrink to the committed baseline (to add one, retire one or raise
//! the baseline in the same PR with a why). A direct launch is held per file instead (launches.rs):
//! launches_direct is a reading, never a gate.
//!
//! - `store ledger-counts --now T [--read-cache DIR] [--chain FILE] [--lessons FILE] [--json]`: every `key=value` line.
//!   FILE holds the chain section's lines, which the caller counts (`kpi --check` hands over the pass's
//!   own chain count, or none, ar-7464).
//! - `store ledger-grown FILE`: the check of the counts in FILE, as `ledger --check` prints it.
//! - `store kpi-unreadable --now T`: an `unreadable:` line for each KPI of the JSON on stdin this machine
//!   cannot count now, exit 2 when there is one, so `kpi --check` never reads it as clear.

use super::io::{self, Cache};
use super::reds::live;
use super::{conf, launches, reads, room};
use crate::ask::sys::Opt;
use crate::bench::{ledger, rules, vals, verbs, worktrees};
use crate::hosts;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The proof state dir, none where no runner ever reported (a CI checkout).
fn proof_dir() -> Option<PathBuf> {
    Some(crate::proof::Env::from_env().state_dir).filter(|d| d.is_dir())
}

/// The roster's lines, read from the confs and the source tree alone, so CI can count a checkout (the
/// ledger workflow): `--check` reads only these. A timer is counted where `agentctl reload` writes one,
/// a switched-on oneshot with a SCHEDULE; reload removes any other, so the live timer dir holds the same
/// count once reloaded. A KIND=call agent is a model call its caller starts, not a runner.
fn roster(launches: usize) -> String {
    let state = proof_dir();
    let (mut runners, mut on, mut bad, mut call, mut timers) = (0, 0, 0, 0, 0);
    let is_call = Ere::new(r#"^KIND=["']?call"#);
    let oneshot = Ere::new(r#"^KIND=["']?oneshot"#);
    let schedule = Ere::new(r#"^SCHEDULE=["']?[^"' ]"#);
    let failed = Ere::new("^(FAILED|STALLED)");
    let settings = fleet_base::checkout::settings().ok();
    for c in live::confs() {
        let body = io::text(&c);
        let any = |re: &Ere| body.lines().any(|l| re.is_match(l));
        if any(&is_call) {
            call += 1;
            continue;
        }
        runners += 1;
        let id = agent_core::paths::file_stem(&c);
        let enabled = settings.as_ref().map(|s| s.runner_enabled(&id, &c));
        if enabled.is_some_and(|e| e.trim_end() == "no") {
            continue;
        }
        on += 1;
        timers += i32::from(any(&oneshot) && any(&schedule));
        let last = state
            .as_ref()
            .zip(live::scheduled_runner(&c, &body))
            .map(|(d, name)| io::text(&d.join(name).join("last-outcome")));
        bad += i32::from(last.is_some_and(|t| t.lines().any(|l| failed.is_match(l))));
    }
    format!(
        "runners={runners}\nrunners_on={on}\nrunners_bad={bad}\nagents_call={call}\ntimers={timers}\nlaunches_direct={}\n",
        launches
    )
}

/// The text of `<state dir>/<runner>/<file>` for every runner.
fn proof_files(dir: &Path, file: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| io::text(&e.path().join(file)))
        .collect()
}

/// The roster, verdict_words (the distinct first words of the last outcomes) and failed_unexplained: the
/// FAILED, STALLED and BLOCKED lines of the last 24h that proof_report wrote "why: unrecorded" on.
fn proof(t: i64) -> String {
    let Some(dir) = proof_dir() else {
        return roster(launches::files().len()) + "verdict_words=0\nfailed_unexplained=?\n";
    };
    let outcomes = proof_files(&dir, "last-outcome");
    let words: BTreeSet<&str> = outcomes
        .iter()
        .flat_map(|t| t.lines())
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    let since = clock::local_is(t - 86400);
    let since = since.get(..19).unwrap_or(&since);
    let activity = proof_files(&dir, "activity.log");
    let unexplained = activity
        .iter()
        .flat_map(|t| t.lines())
        .filter(|l| unexplained(l, since))
        .count();
    format!(
        "{}verdict_words={}\nfailed_unexplained={unexplained}\n",
        roster(launches::files().len()),
        words.len()
    )
}

/// An activity line after `since` (local, compared as text) whose bad outcome has no recorded reason.
fn unexplained(l: &str, since: &str) -> bool {
    let at: String = l
        .split_whitespace()
        .next()
        .map(|w| w.chars().skip(1).take(19).collect())
        .unwrap_or_default();
    at.as_str() > since
        && l.ends_with(" why: unrecorded")
        && agent_core::verdicts::flagged().any(|o| l.contains(&format!(" outcome={o} ")))
}

/// asks_pending and asks_stale, `?` when the hub's asks could not be read.
fn asks() -> String {
    let unread = "asks_pending=?\nasks_stale=?\n";
    super::asks::needs(&Opt::quiet())
        .and_then(|doc| {
            let stale: f64 = conf::get("ASK_STALE_DAYS").parse().ok()?;
            ledger::counts(&doc, stale).ok()
        })
        .map_or_else(|| unread.to_string(), |t| t.trim_end().to_string() + "\n")
}

fn board(cache: &Cache) -> String {
    let r = room::reading(cache);
    format!("board_open={}\nboard_days={}\n", r.open, r.days)
}

/// points_per_pr: Claude weekly points per landed PR, the plans' real price; other sources bill in
/// other units: `-` when the points and the done items were read and no PR landed, `?` when either was
/// not. points_per_pr_short_days follows when a source's points cover less than the window: the fewest
/// days any of them covers.
fn points(t: i64, cache: &Cache) -> String {
    let brief = reads::source_attr(t, cache)
        .ok()
        .and_then(|a| reads::sources_brief(&a));
    points_lines(brief.as_ref())
}

fn points_lines(brief: Option<&Value>) -> String {
    let claude: Vec<&Value> = brief
        .into_iter()
        .flat_map(|b| b.at("sources").items())
        .filter(|s| s.str_at("kind") == "claude" && *s.at("points") != Value::Null)
        .collect();
    let sum = |k: &str| claude.iter().map(|s| s.at(k).f()).sum::<f64>();
    let landed = sum("landed");
    let items = brief.is_some_and(|b| b.at("read").at("items").truthy());
    let per = if landed > 0.0 {
        json::num(vals::round2(sum("points") / landed))
    } else if items && !claude.is_empty() {
        "-".into()
    } else {
        "?".into()
    };
    let short = claude
        .iter()
        .filter(|s| s.at("points_short").truthy())
        .filter_map(|s| s.at("points_days").as_f64())
        .reduce(f64::min)
        .map(|d| format!("points_per_pr_short_days={}\n", json::num(d)));
    format!("points_per_pr={per}\n{}", short.unwrap_or_default())
}

/// loop_dark: the dark episodes still firing: a finding of class human that only pages answered, so the
/// loop saw it and nothing acted (`fleet-bench loop` lists every episode, cleared ones too).
/// lesson_held_share: of the lessons with a sig whose before and after windows are both read, the share
/// that held; `-` when none has a verdict yet, `?` when the verdicts did not read. worktrees_*: the worst roster host against the bar, `?`
/// when a host is dark or lacks the count (worktrees_gc_dark names it).
fn local(t: i64, lessons: Option<&Value>) -> String {
    let dark = conf::bench_dir()
        .and_then(|d| {
            verbs::episodes(
                &d,
                t,
                t - verbs::LOOP_WINDOW_S,
                &crate::bench_store::findings::limits()?,
            )
        })
        .map(|eps| {
            eps.iter()
                .filter(|e| e.at("dark").truthy() && e.at("open").truthy())
                .count()
        });
    let dark = match dark {
        Ok(n) => n.to_string(),
        Err(e) => {
            io::say(&format!("loop_dark: {e}"));
            "?".into()
        }
    };
    let share = match lessons {
        None => "?".into(),
        Some(v) => {
            let (held, recurring) = (v.at("held").f(), v.at("recurring").f());
            match held + recurring > 0.0 {
                true => json::num(vals::round2(held / (held + recurring))),
                false => "-".into(),
            }
        }
    };
    let trees = match worktree_rows() {
        Ok((rows, hosts, stale_h)) => worktrees::ledger(&rows, &hosts, t, stale_h),
        Err(e) => {
            io::say(&e);
            String::new()
        }
    };
    format!("loop_dark={dark}\nlesson_held_share={share}\n{trees}")
}

/// The worktree-gc rows, the roster hosts they are held against and the hours a row may age.
fn worktree_rows() -> Result<(Vec<Value>, Vec<String>, i64), String> {
    let log = match crate::env_set("WORKTREE_GC_LOG") {
        Some(f) => PathBuf::from(f),
        None => agent_core::store::dir("telemetry")
            .map_err(|e| e.to_string())?
            .join("worktree-gc.jsonl"),
    };
    let cfg = hosts::Cfg::from_env();
    let names = hosts::list(&cfg, &cfg.group)
        .iter()
        .map(|h| h.at("name").text())
        .collect();
    Ok((
        worktrees::rows(&log),
        names,
        conf::whole("WORKTREE_GC_STALE_H")?,
    ))
}

/// The worktrees_held reading's `unreadable:` line, none when every roster host answered.
fn worktrees_unreadable(t: i64) -> Result<Option<String>, String> {
    let (rows, hosts, stale_h) = worktree_rows()?;
    Ok(worktrees::unreadable(&rows, &hosts, t, stale_h))
}

/// `kpi-unreadable`'s lines: close_to_start_p90_s off the lease holder, whose log it is, and
/// worktrees_held with a roster host's worktree-gc dark or the roster unread.
fn unreadable(kpis: &Value, t: i64) -> Result<String, String> {
    let has = |k: &str| matches!(kpis, Value::Obj(kv) if kv.iter().any(|(x, _)| x == k));
    let mut lines = String::new();
    if has("close_to_start_p90_s") {
        lines += &super::close::unreadable().unwrap_or_default();
    }
    if has("worktrees_held") || has("worktrees_held_over_7d") {
        lines += &worktrees_unreadable(t)?.unwrap_or_default();
    }
    Ok(lines)
}

/// The JSON a setting's command printed, none when it printed none.
fn command_json(key: &str) -> Option<Value> {
    let words = io::words(&conf::get(key));
    let argv: Vec<&str> = words.iter().map(String::as_str).collect();
    json::parse(&io::command_any(&argv))
}

/// systems_no_skill: registry systems no skill's metadata.system names (skill-drift --systems);
/// report-only, so it is outside the chain (no watch reads it) and improve never picks it.
fn systems() -> String {
    let n = match command_json("BENCH_SYSTEMS_CMD")
        .as_ref()
        .map(|v| v.at("no_skill"))
    {
        Some(Value::Arr(a)) => a.len().to_string(),
        _ => "?".into(),
    };
    format!("systems_no_skill={n}\n")
}

/// What the bash caller reads for the op until each reader is native: the chain counts (`--chain`) and
/// session-outcomes' lesson verdicts (`--lessons`), each a file it may still be writing.
struct Given<'a>(&'a Call);

impl Given<'_> {
    fn read(&self, flag: &str) -> Option<String> {
        self.0.flag(flag).map(|f| io::text(Path::new(f)))
    }
}

/// Every count: the roster, then the fleet's live counts. The sections read on their own, so they run
/// at once in one read cache and print in this order (ar-4590: serial, the kpi call took 345 s at load 13).
fn counts(t: i64, cache: &Cache, given: &Given) -> String {
    std::thread::scope(|s| {
        let sections = [
            s.spawn(move || proof(t)),
            s.spawn(asks),
            s.spawn(move || board(cache)),
            s.spawn(move || points(t, cache)),
            s.spawn(move || {
                local(
                    t,
                    given
                        .read("--lessons")
                        .as_deref()
                        .and_then(json::parse)
                        .as_ref(),
                )
            }),
            s.spawn(systems),
            s.spawn(move || given.read("--chain").unwrap_or_default()),
        ];
        sections
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

/// One line per gated count over the baseline, then the unlisted launches; 1 if any, 2 with no baseline
/// or no launch table. The baseline's format is in its header.
fn check(counts: &str, files: &BTreeSet<String>) -> i32 {
    let file = conf::get("LEDGER_BASELINE");
    let Ok(base) = crate::outcomes::read(Path::new(&file)) else {
        io::say(&format!("no ledger baseline at {file}"));
        return 2;
    };
    let grown = match rules::ledger_check(counts, &base, &conf::get("LEDGER_GATED")) {
        Ok(lines) => lines,
        Err(e) => {
            io::say(&e);
            return 2;
        }
    };
    for l in &grown {
        match l {
            Ok(grew) => io::out(&format!("{grew}\n")),
            Err(unread) => io::say(unread),
        }
    }
    launches::unlisted(files).max(i32::from(!grown.is_empty()))
}

/// `fleet-bench ledger`. The plain and `--json` reads are kept answers, which the bash entry holds.
pub(super) fn verb(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("--launches") => {
            for l in launches::headless(&args[1..]) {
                io::out(&(l + "\n"));
            }
            0
        }
        Some("--check") => {
            let files = launches::files();
            check(&roster(files.len()), &files)
        }
        Some("--unlisted") => launches::unlisted(&launches::files()),
        None | Some("--json" | "--live") => crate::front::ENTRY,
        Some(o) => {
            io::say(&format!("ledger: unknown option {o}"));
            2
        }
    }
}

const OPS: [&str; 3] = ["ledger-counts", "ledger-grown", "kpi-unreadable"];

pub(super) fn op(c: &Call) -> Option<i32> {
    if !OPS.contains(&c.op.as_str()) {
        return None;
    }
    let result = (|| -> Result<i32, String> {
        if c.op == "ledger-grown" {
            let f = c.words.first().ok_or("ledger-grown needs FILE")?;
            return Ok(check(&io::text(Path::new(f)), &launches::files()));
        }
        let t = fleet_base::call::whole(c, "--now")?;
        if c.op == "kpi-unreadable" {
            let kpis = std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?;
            let kpis = json::parse(&kpis).ok_or("stdin holds no JSON")?;
            let lines = unreadable(&kpis, t)?;
            io::out(&lines);
            return Ok(if lines.is_empty() { 0 } else { 2 });
        }
        let all = counts(t, &super::ops::cache(c)?, &Given(c));
        if c.flag("--json").is_none() {
            io::out(&all);
        } else {
            io::out(&(rules::ledger_json(&all)?.to_pretty() + "\n"));
        }
        Ok(0)
    })();
    Some(result.unwrap_or_else(|e| {
        eprintln!("fleet-bench: store: {e}");
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_recent_bad_outcome_with_no_reason_is_unexplained() {
        let line = |at: &str, o: &str, why: &str| format!("[{at}] outcome={o} x why: {why}");
        let since = "2026-12-22T10:00:00";
        let at = "2026-12-22T11:00:00-0500";
        assert!(unexplained(&line(at, "FAILED", "unrecorded"), since));
        assert!(!unexplained(&line(at, "OK", "unrecorded"), since));
        assert!(!unexplained(&line(at, "FAILED", "disk"), since));
        let old = line("2026-12-22T09:00:00-0500", "FAILED", "unrecorded");
        assert!(!unexplained(&old, since));
    }

    #[test]
    fn points_per_pr_reads_claude_sources_alone_and_names_a_short_window() {
        let brief = json::parse(
            r#"{"sources":[{"kind":"claude","points":10,"landed":3,"points_short":true,"points_days":4},{"kind":"claude","points":null,"landed":9},{"kind":"codex","points":5,"landed":1}]}"#,
        );
        assert_eq!(
            points_lines(brief.as_ref()),
            "points_per_pr=3.33\npoints_per_pr_short_days=4\n"
        );
        assert_eq!(points_lines(None), "points_per_pr=?\n");
        let none_landed = |items: bool| {
            json::parse(&format!(
                r#"{{"read":{{"items":{items}}},"sources":[{{"kind":"claude","points":10,"landed":0}}]}}"#
            ))
        };
        assert_eq!(
            points_lines(none_landed(true).as_ref()),
            "points_per_pr=-\n"
        );
        assert_eq!(
            points_lines(none_landed(false).as_ref()),
            "points_per_pr=?\n"
        );
    }
}
