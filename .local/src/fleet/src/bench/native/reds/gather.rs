//! reds_json and its readers: one row per red queue item queued in the last REDS_DAYS, then per
//! merged cleanup item, from what it gathers here (the queue, the titles' grammar (`agent_core::md`), the routes, the
//! quarantines, the holds, what is red now, the board rows that own a red, the PR ledger) and the
//! math of src/bench/reds.rs. The `reds`, `skills` and `landed` verbs and the reds KPI lines read it.

use super::super::io::{self, Cache};
use super::super::{conf, reads};
use super::{hold, live};
use crate::bench::causes::Cause;
use crate::bench::{board, reds, routes, watch};
use crate::triage_files::{fresh, SPENT_STALE_MIN};
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

/// The queue items of the last `days` days, one value each (TRIAGE_ITEMS_CMD under the read cache).
pub fn queue_items(cache: &Cache, now: i64, days: i64) -> Result<Vec<Value>, String> {
    let mut argv = io::words(&conf::get("TRIAGE_ITEMS_CMD"));
    argv.extend([
        "--since".into(),
        fleet_base::clock::local_day(now - days * 86400),
    ]);
    match cache.read(&argv) {
        (0, text) => board::values_in(&text, "the queue"),
        (rc, _) => Err(format!("exit {rc}")),
    }
}

/// "<taken epoch> TAB <watch>" for each watch a live quarantine holds at `now` (open, and covering
/// every red line): its red waits on the owner the quarantine names. The taken epoch is when its
/// covers were last taken (`<watch>.quarantine.taken`), else its AT field, the first start a renewal
/// keeps for the cap: a fix that merged before the owner retook the covers is the owner's, one that
/// merged after still counts (ar-9156).
fn quarantined(now: i64) -> Vec<String> {
    let Some(dir) = crate::bench::watch::quarantine_dir() else {
        return Vec::new();
    };
    let state = super::set("TRIAGE_WATCH_STATE");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|x| x == "quarantine"));
    files.sort();
    let field = |p: &Path, i: usize| {
        watch::read_fields(&p.to_string_lossy())
            .get(i)
            .cloned()
            .unwrap_or_default()
    };
    files
        .iter()
        .filter_map(|f| {
            let n = f.file_stem()?.to_string_lossy().into_owned();
            if !watch::quarantined(&dir, &state, &n, now) {
                return None;
            }
            let taken = field(&f.with_extension("quarantine.taken"), 0);
            let at = if agent_core::digits(&taken) {
                taken
            } else {
                field(f, 2)
            };
            Some(format!("{at}\t{n}"))
        })
        .collect()
}

/// board-keys.sh cause_key: a row's `cause:` token back to its key (`t.a:r`, `=HH` a byte, `+` a
/// space in r), as `<t>(<a>): <r>`; None for a token that is no cause.
pub fn cause_key(c: &str) -> Option<String> {
    let re = Ere::new(r"^([a-z0-9A-F=-]+)\.([a-z0-9A-F=-]+):(.*)$");
    if !re.is_match(c) {
        return None;
    }
    let un = |s: &str| {
        let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
        while i < b.len() {
            let hex = b[i + 1..]
                .iter()
                .take(2)
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            if b[i] == b'=' && hex > 0 {
                let h = std::str::from_utf8(&b[i + 1..i + 1 + hex]).unwrap_or("0");
                out.push(u8::from_str_radix(h, 16).unwrap_or(0));
                i += 1 + hex;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    let (t, a, r) = (
        re.group(c, 1),
        re.group(c, 2),
        re.group(c, 3).replace('+', " "),
    );
    Some(format!("{}({}): {}", un(&t), un(&a), un(&r)))
}

/// "id TAB key" for each open or started row fleet-bench filed with a cause, from `notes ptask
/// <board> --owner agent list --all`'s rows; the key is read off the cause, whatever the title says.
fn rowed(rows: &str) -> Vec<String> {
    let comment = Ere::new("<!--.*-->");
    let open = Ere::new(r"^- \[[ /]\]");
    let (cause_re, origin_re) = (
        Ere::new("(<!--| )cause:[^ ]+"),
        Ere::new("(<!--| )origin:[^ ]+"),
    );
    rows.lines()
        .filter_map(|l| {
            let raw = l.split('\t').nth(3)?;
            let m = comment.each(raw).into_iter().next()?;
            let token = |re: &Ere| {
                re.each(&m)
                    .first()
                    .map(|t| t[t.find(':').unwrap_or(0) + 1..].to_string())
            };
            let (cause, origin) = (token(&cause_re)?, token(&origin_re)?);
            if !open.is_match(raw) || origin != "fleet-bench" {
                return None;
            }
            let id = agent_core::sheet_rows::row_id(raw)?;
            Some(format!("{id}\t{}", cause_key(&cause)?))
        })
        .collect()
}

/// What the last triage pass read red (TRIAGE_REDS_FILE); None when none finished in the last
/// `SPENT_STALE_MIN` minutes, so a stopped triage holds no red back from reds_unfixed.
fn seen(now: i64) -> Option<reds::Seen> {
    let file = conf::get("TRIAGE_REDS_FILE");
    let now = UNIX_EPOCH + Duration::from_secs(now.try_into().ok()?);
    let text = fresh(Path::new(&file), SPENT_STALE_MIN, now)?;
    let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
    let at = at.duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
    Some(reds::seen(&String::from_utf8_lossy(&text), at))
}

/// The open rows of the KPI_BOARD board fleet-bench keyed; Err after saying so when unread.
fn board_rows(cache: &Cache) -> Result<Vec<String>, ()> {
    let mut argv = io::words(&super::set("BENCH_NOTES_CMD"));
    let board = conf::get("KPI_BOARD");
    argv.extend(["ptask", &board, "--owner", "agent", "list", "--all"].map(String::from));
    match cache.read(&argv) {
        (0, text) => Ok(rowed(&text)),
        _ => {
            io::say(&format!("reds: cannot read the {board} board"));
            Err(())
        }
    }
}

/// Triage's patience with a closed fix, from triage's settings.
fn proves(now: i64) -> Result<Cause, String> {
    Ok(Cause::patience(
        now,
        conf::whole("TRIAGE_WATCH_AFTER")?,
        conf::whole("TRIAGE_PROVES_MAX")?,
        conf::whole("TRIAGE_PROVES_DAYS")? * 86400,
    ))
}

/// reds_json: each red fix's row, then each merged cleanup's (src/bench/reds.rs rows), and whether
/// a read was partial: a cleanup hold or the board could not be read, so a red that hold should key
/// may be missing from live (a fix can read fixed while its red is not gone) and a miss its board
/// row owns reads unowned. Err, after saying why, when the queue or the titles cannot be read.
pub fn reds_json(cache: &Cache, now: i64, days: i64) -> Result<(Vec<Value>, bool), ()> {
    hold::keep_days(days);
    let fail = |e: String| io::say(&format!("reds: {e}"));
    let items = queue_items(cache, now, days).map_err(|_| {
        io::say(&format!(
            "reds: cannot read the queue ({})",
            conf::get("TRIAGE_ITEMS_CMD")
        ))
    })?;
    let items = Value::Arr(reds::red_cleanup(items).map_err(fail)?);
    let titles = reds::titles(&items).map_err(fail)?;
    let routed = match routes::table_at(Some(&super::set("TRIAGE_ROUTES"))) {
        Ok(t) if !titles.is_empty() => routes::routed(&t, &titles.join("\n"), None),
        _ => String::new(),
    };
    let watch = live::watch_reds().map_err(|e| io::say(&e)).ok();
    let ledger_runs = hold::Ledger::read();
    let (holds, mut partial) = hold::reds(now, &items, watch.as_ref(), &ledger_runs);
    let live = live::reds_live(now, &holds, watch.as_ref());
    let rowed = if live.is_empty() {
        Vec::new()
    } else {
        board_rows(cache).unwrap_or_else(|_| {
            partial = true;
            Vec::new()
        })
    };
    let ledger = match hold::ci_file().map(std::fs::read_to_string) {
        Some(Ok(t)) => t,
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
            fail(format!("the PR ledger: {e}"));
            return Err(());
        }
        _ => String::new(),
    };
    let moved = hold::reds_moved(&ledger_runs, &ledger, &items);
    let lines = |t: &str| -> Vec<String> {
        t.lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    };
    let f = reds::Facts {
        live,
        watches: reds::watch_trips(&super::state()),
        holds: Value::Arr(holds),
        parsed: crate::red_fix::parsed(&titles),
        alerted: reds::routed(&lines(&routed)),
        quarantined: reds::quarantined(&quarantined(now)),
        merged_at: reds::merged_at(&ledger, &moved),
        moved,
        rowed: reds::rowed(&rowed),
        seen: seen(now),
        proves: proves(now).map_err(fail)?,
        now: now as f64,
        hold_s: (conf::whole("HOLD_HOURS").map_err(fail)? * 3600) as f64,
        samples: conf::whole("REDS_ETA_SAMPLES").map_err(fail)? as f64,
    };
    Ok((reds::rows(&items, &f).map_err(fail)?, partial))
}

/// The reds KPI lines: merged fixes whose red is back or never went (reds_unfixed), and the median
/// minutes from queued to merged (red_fix_min_p50), `?` when the queue cannot be read; reds_unfixed
/// alone is `?` on a partial read, since it reads what is red now and who owns it.
pub fn counts(cache: &Cache, now: i64, fix: i64, days: i64) -> String {
    let Ok((rows, partial)) = reds_json(cache, now, days) else {
        return "reds_unfixed=?\nred_fix_min_p50=?\n".into();
    };
    reds::counts(&rows, fix as f64, partial).unwrap_or_else(|e| {
        io::say(&format!("reds: {e}"));
        "reds_unfixed=?\nred_fix_min_p50=?\n".into()
    })
}

/// A whole day count of 1 or more, as `^[1-9][0-9]*$` reads it.
fn day_count(s: Option<&String>) -> Option<&String> {
    s.filter(|d| {
        d.bytes().next().is_some_and(|b| b != b'0') && d.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The window of `reds`: `--days` else the REDS_DAYS setting, as text and as a count.
fn reds_window(window: Option<String>) -> Option<(String, i64)> {
    let days = window.unwrap_or_else(|| conf::get("REDS_DAYS"));
    let n = day_count(Some(&days)).and_then(|d| d.parse::<i64>().ok())?;
    Some((days, n))
}

/// `fleet-bench reds [--json] [--days N]`: the red fixes and cleanups of the last N days.
pub fn reds_verb(args: &[String]) -> i32 {
    let mut json = false;
    let mut window = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--days" if i + 1 < args.len() => {
                i += 1;
                window = Some(args[i].clone());
            }
            _ => {
                io::say("usage: fleet-bench reds [--json] [--days N]");
                return 2;
            }
        }
        i += 1;
    }
    let Some((days, window)) = reds_window(window) else {
        io::say("reds: --days takes a day count");
        return 2;
    };
    let Ok(cache) = Cache::open().map_err(|e| io::say(&e)) else {
        return 1;
    };
    let Ok((rows, partial)) = reds_json(&cache, io::now(), window) else {
        return 1;
    };
    if partial {
        let u = format!("unreadable: a cleanup hold or the {} board could not be read, so a fix below may read fixed while its red is live", conf::get("KPI_BOARD"));
        // --json keeps exit 0 and its rows for the overviews, so it says it on stderr
        if json {
            io::say(&u);
        } else {
            io::out(&format!("{u}\n"));
        }
    }
    if json {
        io::out(&io::json_lines(&rows));
        return 0;
    }
    if rows.is_empty() {
        io::out(&format!("no red fix queued in the last {days} days\n"));
        return 0;
    }
    let backs = conf::get("TRIAGE_CAUSE_BACKS")
        .trim()
        .parse()
        .unwrap_or(2.0);
    match reds::table(&rows, &days, backs) {
        Ok(t) => {
            io::out(&t);
            0
        }
        Err(e) => {
            io::say(&format!("reds: {e}"));
            1
        }
    }
}

/// The done items finished since `days` before `now` (BENCH_DONE_ITEMS_CMD under the read cache).
fn done_items(cache: &Cache, now: i64, days: i64) -> Option<String> {
    let mut argv = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    argv.extend([
        "--since".into(),
        fleet_base::clock::local_day(now - days * 86400),
    ]);
    match cache.read(&argv) {
        (0, text) => Some(text),
        _ => None,
    }
}

/// reds_json's rows as a file for a store op, or `--no-reds` when it could not be read (it said
/// why; the reds columns read unknown, the rest stands).
fn reds_flag(
    cache: &Cache,
    now: i64,
    days: i64,
) -> Result<(Vec<String>, Option<io::Temp>), String> {
    match reds_json(cache, now, days) {
        Ok((rows, _)) => {
            let t = io::Temp::new(io::json_lines(&rows).as_bytes())?;
            Ok((vec!["--reds".into(), t.arg()], Some(t)))
        }
        Err(()) => Ok((vec!["--no-reds".into()], None)),
    }
}

/// Runs a scoring op, then prints its JSON or its table op's text.
fn score(args: Vec<String>, json: bool, table: &str) -> i32 {
    let (rc, j) = crate::bench::cli::answer(&args, b"", false);
    if rc != 0 {
        return rc;
    }
    if json {
        io::out(&j);
        return 0;
    }
    let (rc, text) = crate::bench::cli::answer(&[table.into()], j.as_bytes(), false);
    io::out(&text);
    rc
}

fn path(p: Result<std::path::PathBuf, String>) -> Result<String, String> {
    p.map(|p| p.display().to_string())
}

/// The scored table of `skills` over `window` days (else BENCH_QUEUE_DAYS).
fn skills_score(window: Option<&str>, json: bool) -> Result<i32, String> {
    let days = match window {
        Some(d) => d
            .parse::<i64>()
            .map_err(|_| "skills: --days takes a day count".to_string())?,
        None => conf::whole("BENCH_QUEUE_DAYS")?,
    };
    let cache = Cache::open()?;
    let now = io::now();
    let (reds, _keep) = reds_flag(&cache, now, days)?;
    let items = io::Temp::new(done_items(&cache, now, days).unwrap_or_default().as_bytes())?;
    let moved = hold::ci_moved(&hold::Ledger::read()).to_json();
    let ci = hold::ci_file().map_or(String::new(), |f| f.display().to_string());
    let mut a: Vec<String> = vec![
        "skills-json".into(),
        "--days".into(),
        days.to_string(),
        "--skills-dir".into(),
        super::set("BENCH_SKILLS_DIR"),
        "--outcomes-dir".into(),
        path(conf::outcomes_dir())?,
        "--items".into(),
        items.arg(),
    ];
    a.extend(reds);
    a.extend(["--ci".into(), ci, "--moved".into(), moved]);
    Ok(score(a, json, "skills-table"))
}

/// `fleet-bench skills [--days N] [--json]`: per skill, the queue items finished in the last
/// BENCH_QUEUE_DAYS whose sessions ran it, joined to what came of them (src/bench/skills.rs scores).
pub fn skills_verb(args: &[String]) -> i32 {
    let mut json = false;
    let mut window = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--days" => {
                let Some(d) = day_count(args.get(i + 1)) else {
                    io::say("skills: --days takes a day count");
                    return 2;
                };
                window = Some(d.clone());
                i += 1;
            }
            _ => {
                io::say("usage: fleet-bench skills [--days N] [--json]");
                return 2;
            }
        }
        i += 1;
    }
    match skills_score(window.as_deref(), json) {
        Ok(0) => 0,
        Ok(rc) if rc == 2 => rc,
        r => {
            if let Err(e) = r {
                io::say(&e);
            }
            io::say("the queue, the outcomes or the run-type profiles are unreadable");
            1
        }
    }
}

/// `fleet-bench landed [--project P] [--days N] [--json]`: what the work that landed was, where it
/// came from, what it was for, what it cost and what of it held (src/bench/landed.rs scores).
pub fn landed_verb(args: &[String]) -> i32 {
    let (json, project, window) = match landed_args(args) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    match landed_run(&project, json, window) {
        Ok(rc) => rc,
        Err(e) => {
            io::say(&e);
            1
        }
    }
}

/// landed's flags: (--json, the project, --days); a day count is LANDED_DAYS's when none is given. Err is the
/// usage exit, said.
fn landed_args(args: &[String]) -> Result<(bool, String, Option<String>), i32> {
    let (mut json, mut project, mut window) = (false, "agent-runtime".to_string(), None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--project" => {
                match args.get(i + 1).filter(|p| !p.is_empty()) {
                    Some(p) => project = p.clone(),
                    None => {
                        io::say("landed: --project needs a name");
                        return Err(2);
                    }
                }
                i += 1;
            }
            "--days" => {
                let Some(d) = day_count(args.get(i + 1)) else {
                    io::say("landed: --days takes a day count");
                    return Err(2);
                };
                window = Some(d.clone());
                i += 1;
            }
            _ => {
                io::say("usage: fleet-bench landed [--project P] [--days N] [--json]");
                return Err(2);
            }
        }
        i += 1;
    }
    Ok((json, project, window))
}

/// landed's gather: its inputs read, then landed-json (and with no --json, landed-table) scores them.
fn landed_run(project: &str, json: bool, window: Option<String>) -> Result<i32, String> {
    let days = match window {
        Some(d) => d
            .parse::<i64>()
            .map_err(|_| "landed: --days takes a day count".to_string())?,
        None => conf::whole("LANDED_DAYS")?,
    };
    let cache = Cache::open()?;
    let now = io::now();
    let ingest = reads::ingest_path(&cache);
    if !agent_core::paths::readable(&ingest) {
        return Err(
            "landed: the chain event log cannot be read ($BENCH_INGEST, or the lease holder's)"
                .into(),
        );
    }
    let items = done_items(&cache, now, days).ok_or_else(|| {
        format!(
            "landed: the queue's done items cannot be read ({})",
            conf::get("BENCH_DONE_ITEMS_CMD")
        )
    })?;
    let items = io::Temp::new(items.as_bytes())?;
    let (reds, _keep) = reds_flag(&cache, now, days)?;
    let effect = conf::bench_dir()?.join("effect.jsonl");
    let effect = io::Temp::new(&std::fs::read(effect).unwrap_or_default())?;
    let mut a: Vec<String> = vec![
        "landed-json".into(),
        "--project".into(),
        project.into(),
        "--days".into(),
        days.to_string(),
        "--now".into(),
        now.to_string(),
        "--outcomes-dir".into(),
        path(conf::outcomes_dir())?,
        "--ingest".into(),
        ingest.display().to_string(),
        "--items".into(),
        items.arg(),
        "--effect".into(),
        effect.arg(),
    ];
    a.extend(reds);
    Ok(score(a, json, "landed-table"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cause_key_reads_a_cause_back_to_its_key() {
        assert_eq!(
            cause_key("fix.runner:nightly+is+failed").as_deref(),
            Some("fix(runner): nightly is failed")
        );
        assert_eq!(
            cause_key("check.watch:a=2Fb").as_deref(),
            Some("check(watch): a/b")
        );
        assert_eq!(cause_key("no cause"), None);
    }

    #[test]
    fn rowed_keeps_an_open_keyed_fleet_bench_row() {
        let row = |box_: &str, origin: &str| {
            format!("1\t2\tt\t- [{box_}] x <!-- id:ar-12 cause:fix.runner:a+b origin:{origin} -->")
        };
        let rows = [
            row(" ", "fleet-bench"),
            row("x", "fleet-bench"),
            row("/", "other"),
        ]
        .join("\n");
        assert_eq!(rowed(&rows), vec!["ar-12\tfix(runner): a b".to_string()]);
        // NEGATIVE CONTROL: a token that only opens like a row id is none, so its row is not read
        for id in ["abcdef-1", "ar-12x"] {
            let odd = row(" ", "fleet-bench").replace("id:ar-12 ", &format!("id:{id} "));
            assert_eq!(rowed(&odd), Vec::<String>::new(), "{id}");
        }
    }

    #[test]
    fn landed_days_arrive_as_a_value_and_the_environment_stays_as_it_was() {
        let args: Vec<String> = ["--days", "30", "--json"].map(String::from).to_vec();
        let (json, project, window) = landed_args(&args).unwrap();
        assert_eq!((json, project.as_str()), (true, "agent-runtime"));
        assert_eq!(window.as_deref(), Some("30"));
        assert!(std::env::var_os("LANDED_DAYS").is_none());
        // NEGATIVE CONTROL: no --days leaves the setting's own default to read
        assert_eq!(landed_args(&[]).unwrap().2, None);
        assert_eq!(landed_args(&["--days".to_string(), "0".into()]), Err(2));
    }
}
