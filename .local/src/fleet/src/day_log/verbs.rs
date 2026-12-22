//! The verbs: `snapshot` writes a day's record, `json` and `show` read it, `finalize` writes its
//! notes ref, `nightly` closes a finished day and `week` compares it with the one before.

use super::{ci, gather, load, run, settings, show, week, words};
use crate::json::Value;
use crate::sessions::git::nonempty;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOOL: &str = "day-log";

const HELP: &str = "\
day-log - what a day merged, in the status shape (Done, Doing, Next, Needs you): every PR you merged in any repo, what is still open, what
waits on you, and the fleet's telemetry, kept as one record per day. \"PRs merged\" is its own count, the one the hub-core
Done today card reads; Shipped and Checks (queue items closed with and without a merge) are that card's figures. The hub Log tab
(`hub`, Prefix i, then 6) renders the records; day-log.timer snapshots today every 5 min on the fleet-lease holder.

  day-log snapshot [--date D]   gather the day and write DAYLOG_DIR/<D>.json, print its path; today's record
                                has one writer, the fleet-lease holder, which also publishes it as day_log.prom,
                                and a machine another holds the lease on writes nothing and prints the synced copy's path
  day-log json [--date D]       the day's record: a past day is read, and so is today's when the timer gathered it under
                                DAYLOG_FRESH_S ago (a gather takes a minute); an older one is gathered first (on the holder)
  day-log show [--date D]       the day as markdown, every PR listed with its author, and who did what
  day-log finalize [--date D]   re-gather D (default yesterday), write its notes ref
                                refs/<D>/shipped.md, print one summary line
  day-log nightly [--date D]    close a finished day (the nightly-measure runner's token-usage step): token
                                snapshot, CI, finalize and the week; a Sunday also files the week's gate changes
  day-log week [--date D] [--json | --line]   \"what moved\": 7 finished days against the 7 before
Deterministic, no model. The live sections (waiting on you, fleet, done, scorecard) are read while the day is today
and kept as last seen once it is past.
";

/// A failure that was already said, with the exit code it leaves.
struct Exit(i32);

type Done = Result<(), Exit>;

/// Say `msg` and fail with `code`.
fn fail(code: i32, msg: &str) -> Exit {
    crate::call::say(TOOL, msg);
    Exit(code)
}

pub fn cli(args: &[String]) -> i32 {
    let (verb, rest) = match args.split_first() {
        Some((v, r)) => (v.as_str(), r),
        None => ("", args),
    };
    let done = match verb {
        "snapshot" | "json" | "show" | "finalize" | "nightly" => dated(verb, rest),
        "week" => week_verb(rest),
        "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        _ => {
            eprint!("{HELP}");
            Err(Exit(2))
        }
    };
    match done {
        Ok(()) => 0,
        Err(Exit(code)) => code,
    }
}

fn a_day(day: &str) -> bool {
    crate::clock::day_num(day).is_some_and(|n| crate::clock::utc_z(n * 86_400).starts_with(day))
}

fn dir() -> Result<PathBuf, Exit> {
    settings::dir().map_err(|e| fail(2, &e))
}

/// A verb that takes `--date D`: today for the reads, yesterday for the closes.
fn dated(verb: &str, args: &[String]) -> Done {
    let mut day = String::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if a != "--date" {
            return Err(fail(2, &format!("unknown argument {a}")));
        }
        day = args.next().cloned().unwrap_or_default();
    }
    if day.is_empty() {
        day = match verb {
            "finalize" | "nightly" => settings::yesterday(),
            _ => settings::today(),
        };
    }
    if !a_day(&day) {
        return Err(fail(2, "--date takes YYYY-MM-DD"));
    }
    if day > settings::today() {
        return Err(fail(2, &format!("{day} has not happened yet")));
    }
    let dir = dir()?;
    match verb {
        "snapshot" => {
            if let Some(file) = snapshot(&dir, &day, None)? {
                println!("{}", file.display());
            }
        }
        "json" => {
            let file = current(&dir, &day)?;
            let text =
                std::fs::read(&file).map_err(|e| fail(1, &format!("{}: {e}", file.display())))?;
            std::io::Write::write_all(&mut std::io::stdout(), &text).map_err(|_| Exit(1))?;
        }
        "show" => {
            let file = current(&dir, &day)?;
            print!("{}", page(&dir, &read(&file)?));
        }
        "finalize" => finalize(&dir, &day, None)?,
        _ => nightly(&dir, &day)?,
    }
    Ok(())
}

fn record_of(dir: &Path, day: &str) -> PathBuf {
    dir.join(format!("{day}.json"))
}

fn read(file: &Path) -> Result<Value, Exit> {
    match load(&file.display().to_string()) {
        Value::Null => Err(fail(1, &format!("{} is not a record", file.display()))),
        v => Ok(v),
    }
}

fn page(dir: &Path, record: &Value) -> String {
    let week = week::agents_tally(dir, &record.at("date").text());
    show::markdown(record, &week, settings::now())
}

/// Who may write today's record: `Ok(true)` with the lease held, `Ok(false)` with no holder known,
/// `Err(None)` when another machine holds it.
///
/// Today's record has one writer, the fleet-lease holder (ar-9016): every host's day-log.timer wrote
/// its own gather into the synced store, so Done today's PRs merged read whichever host wrote last
/// (workstation 88 at 04:30, razer 95 at 04:36). A machine that cannot tell (held exit 2: no holder
/// known, no peer clone) writes, as merge-lease keeps its own copy then. held is this machine's last
/// read of the lease, so a handover can leave two writers for up to one renew (a minute), as it does
/// for every merge=lease file.
fn lease() -> Result<bool, Option<Exit>> {
    let argv = ["fleet-lease".to_string(), "held".into()];
    let got = run(&argv, b"").map_err(|e| Some(fail(1, &e)))?;
    let why = format!("{}{}", got.text(), got.err);
    let why = why.trim_end_matches('\n');
    match got.code {
        0 => Ok(true),
        2 => Ok(false),
        1 => {
            let why = why.strip_prefix("fleet-lease: ").unwrap_or(why);
            crate::call::say(TOOL, &format!(
                "today's record is the lease holder's to write ({why}), so this machine reads its synced copy"
            ));
            Err(None)
        }
        // A missing or broken fleet-lease must not make every machine a writer again.
        code => {
            let why: String = why.chars().take(200).collect();
            Err(Some(fail(
                1,
                &format!("could not read the fleet lease (fleet-lease held exit {code}: {why}), so today's record is not written"),
            )))
        }
    }
}

/// Gather `day` and write its record, `ci` being a finished day's CI read; the file, or `None` for a
/// machine that neither writes it nor has a copy.
fn snapshot(dir: &Path, day: &str, ci: Option<Value>) -> Result<Option<PathBuf>, Exit> {
    std::fs::create_dir_all(dir).map_err(|e| fail(1, &format!("{}: {e}", dir.display())))?;
    let out = record_of(dir, day);
    let today = day == settings::today();
    let held = match today.then(lease) {
        Some(Err(None)) => return Ok(Some(out).filter(|f| nonempty(f))),
        Some(Err(Some(exit))) => return Err(exit),
        Some(Ok(held)) => held,
        None => false,
    };
    let unwritten = |why: String| {
        crate::call::say(TOOL, &why);
        fail(1, &format!("could not write {}", out.display()))
    };
    let lock = std::fs::File::options()
        .create(true)
        .truncate(true)
        .write(true)
        .open(dir.join(".lock"))
        .and_then(|f| f.lock().map(|()| f))
        .map_err(|e| unwritten(format!("{}/.lock: {e}", dir.display())))?;
    let start = super::local(day, 0, "00:00").map_err(unwritten)?;
    let end = super::local(day, 1, "00:00").map_err(unwritten)?;
    let prev = load(&out.display().to_string());
    let mut record = gather::record(day, prev.clone()).map_err(unwritten)?;
    super::enrich(&mut record, start, end, &prev, ci);
    agent_core::files::replace(&out, &(record.to_json() + "\n"))
        .map_err(|e| unwritten(e.to_string()))?;
    drop(lock);
    // Only today's record is today's numbers: re-gathering a past day must not overwrite them. Only
    // the fleet-lease holder publishes: a machine that cannot tell would be a second reading of each
    // agent_day gauge (razer 66 vs 77, ar-4373), and fleet-lease renew removes the copy a handover
    // leaves.
    if today && held && publish(&record).is_err() {
        crate::call::say(TOOL, "could not write day_log.prom");
    }
    Ok(Some(out))
}

/// Today's numbers for Prometheus, in node_exporter's collector directory; nothing on a machine with
/// none.
fn publish(record: &Value) -> std::io::Result<()> {
    let Some(dir) = crate::acct::cli::textfile_dir() else {
        return Ok(());
    };
    let file = Path::new(&dir).join("day_log.prom");
    crate::acct::cli::replace(&file, metrics(record).as_bytes(), 0o644)
}

fn metrics(record: &Value) -> String {
    use crate::promtext::gauge;
    let mut out = String::new();
    let merged: Vec<&Value> = record.at("merged").items().iter().collect();
    let by_area = crate::json::group_by(merged, |m| m.at("area").clone())
        .into_iter()
        .map(|g| {
            let labels = vec![("area", g[0].at("area").clone())];
            (labels, crate::json::count(g.len()))
        })
        .collect();
    gauge(
        &mut out,
        "agent_day_merged",
        "PRs merged today, by day-log area.",
        by_area,
    );
    let cost = record
        .at("usage")
        .items()
        .iter()
        .filter(|r| r.at("project").as_str() != Some("TOTAL"))
        .map(|r| {
            let labels = vec![("project", r.at("project").clone())];
            (labels, r.at("cost_usd").clone())
        })
        .collect();
    gauge(
        &mut out,
        "agent_day_cost_usd",
        "Spend today in USD, by project (agent-usage).",
        cost,
    );
    out
}

/// The age in seconds of the record at `file`.
fn age(file: &Path) -> Option<i64> {
    let at = load(&file.display().to_string()).at("gathered_at").text();
    Some(settings::now() - super::epoch(&at)? as i64)
}

fn seconds(var: &str) -> i64 {
    settings::get(var).parse().unwrap_or(0)
}

/// The record `json` and `show` read: today's gathered first when it is missing or old.
fn current(dir: &Path, day: &str) -> Result<PathBuf, Exit> {
    let file = record_of(dir, day);
    if day != settings::today() {
        return match nonempty(&file) {
            true => Ok(file),
            false => Err(fail(
                1,
                &format!("no record for {day} (day-log snapshot --date {day} gathers it)"),
            )),
        };
    }
    let fresh =
        nonempty(&file) && age(&file).is_some_and(|a| (0..seconds("DAYLOG_FRESH_S")).contains(&a));
    if !fresh {
        snapshot(dir, day, None)?;
    }
    if !nonempty(&file) {
        return Err(fail(
            1,
            "no record for today yet: the fleet-lease holder writes it, and store-sync brings it here",
        ));
    }
    // A synced copy gathered long ago means the holder's timer or this machine's store-sync stopped.
    if let Some(a) = age(&file).filter(|a| *a > seconds("DAYLOG_STALE_S")) {
        crate::call::say(TOOL, &format!(
            "today's record was gathered {} min ago ({}): check day-log.timer on the fleet-lease holder and store-sync here",
            a / 60,
            file.display()
        ));
    }
    Ok(file)
}

fn finalize(dir: &Path, day: &str, ci: Option<Value>) -> Done {
    let file = snapshot(dir, day, ci)
        .ok()
        .flatten()
        .filter(|f| nonempty(f))
        .ok_or_else(|| fail(1, &format!("no record for {day} to finalize")))?;
    let record = read(&file)?;
    let refs = Path::new(&settings::get("DAYLOG_REFS_DIR")).join(day);
    let out = refs.join("shipped.md");
    // `generated: true` classes it as a digest for `notes report` and keeps it out of the knowledge
    // engine's sources.
    let body = format!("---\ngenerated: true\n---\n\n{}", page(dir, &record));
    std::fs::create_dir_all(&refs)
        .and_then(|()| agent_core::files::replace(&out, &body))
        .map_err(|e| fail(1, &format!("could not write {}: {e}", out.display())))?;
    let merged = record.at("merged").items();
    let mut repos: Vec<String> = merged.iter().map(|m| m.at("repo").text()).collect();
    repos.sort();
    repos.dedup();
    let prs = if merged.len() == 1 { "PR" } else { "PRs" };
    println!("{} {prs} merged across {} repos", merged.len(), repos.len());
    Ok(())
}

/// Run a command of setting `var`, its streams passed through; true when it exited 0.
fn passes(var: &str, args: &[&str], guard: Option<&str>, quiet: bool) -> bool {
    let Ok(argv) = words(var, "") else {
        return false;
    };
    let mut command = match guard {
        Some(secs) => {
            let mut c = Command::new("timeout");
            c.arg(secs).args(&argv);
            c
        }
        None => {
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
    };
    command.args(args);
    if quiet {
        command.stdout(Stdio::null());
    }
    crate::status(&mut command).is_ok_and(|s| s.success())
}

fn nightly(dir: &Path, day: &str) -> Done {
    if day == settings::today() {
        return Err(fail(2, &format!("{day} is not over yet")));
    }
    // Each step that failed is named, so the runner's why says where to look.
    let mut failed = Vec::new();
    if !passes(
        "DAYLOG_USAGE_CMD",
        &["tokens", "snapshot", "--date", day],
        None,
        false,
    ) {
        failed.push("tokens");
    }
    // Minutes of GitHub reads, made here and not under the record's lock.
    let ci = match ci::read_day(day) {
        Ok((read, ok)) => {
            if !ok {
                failed.push("ci");
            }
            Some(read)
        }
        Err(e) => {
            crate::call::say(TOOL, &e);
            failed.push("ci");
            None
        }
    };
    if finalize(dir, day, ci).is_err() {
        failed.push("finalize");
    }
    match week::write(dir, day) {
        Ok(file) => println!("{}", file.display()),
        Err(e) => {
            crate::call::say(TOOL, &e);
            failed.push("week");
        }
    }
    // Sunday closes the week: the gate changes it merged go to the inbox as one report.
    let sunday = crate::clock::day_num(day).is_some_and(|n| (n + 3).rem_euclid(7) == 6);
    let guard = settings::get("DAYLOG_GATES_TIMEOUT");
    let gates = ["gates", "--file", "--until", day];
    if sunday && !passes("DAYLOG_BENCH_CMD", &gates, Some(&guard), true) {
        failed.push("gates");
    }
    report(day, &failed)
}

/// The night's outcome, for the token-usage step of the nightly-measure runner.
fn report(day: &str, failed: &[&str]) -> Done {
    let rc = i32::from(!failed.is_empty());
    let mut why = format!("day-log nightly {day} rc={rc}");
    if rc != 0 {
        crate::call::say(TOOL, &format!("nightly {day} failed: {}", failed.join(" ")));
        why += &format!(", failed: {}", failed.join(" "));
    }
    let env = crate::proof::Env::from_env();
    if !env.name.is_empty() {
        let verdict = if rc == 0 { "WORKED" } else { "FAILED" };
        crate::proof::outcome(&env, &env.name, verdict, &why, &[]);
    }
    match rc {
        0 => Ok(()),
        _ => Err(Exit(rc)),
    }
}

fn week_verb(args: &[String]) -> Done {
    let (mut date, mut write, mut json, mut line) = (None, false, false, false);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--write" => write = true,
            "--json" => json = true,
            "--line" => line = true,
            "--date" => date = Some(args.next().cloned().unwrap_or_default()),
            other => match other.strip_prefix("--date=") {
                Some(d) => date = Some(d.to_string()),
                None => return Err(fail(2, &format!("unknown argument {other}"))),
            },
        }
    }
    if date.as_deref().is_some_and(|d| !a_day(d)) {
        return Err(fail(2, "--date takes YYYY-MM-DD"));
    }
    let dir = dir()?;
    if write {
        let end = date.unwrap_or_else(settings::yesterday);
        let file = week::write(&dir, &end).map_err(|e| fail(1, &e))?;
        println!("{}", file.display());
        return Ok(());
    }
    let form = match (line, json) {
        (true, _) => week::As::Line,
        (false, true) => week::As::Json,
        _ => week::As::Markdown,
    };
    let text = week::show(&dir, date.as_deref(), form).map_err(|e| fail(1, &e))?;
    print!("{text}");
    Ok(())
}
