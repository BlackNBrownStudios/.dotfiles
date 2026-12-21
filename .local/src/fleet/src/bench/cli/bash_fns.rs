//! Ops that each replace one fleet-bench bash function whole, its body now one call to the op
//! (bash-callgraph's band 0, plan P144), or the jq of one in band 1 whose reads stay bash (plan
//! P145: waits, close-start, trainee-days, vitals; plan P146, `band1`: the jq, awk and sed of
//! chain, core, findings and scorecard; plan P147, `band2`: those of kpi, forecast and sample at
//! depth 2 and 3). The canary verb is native (plan P248, bench/canary_cmd), which calls verdict,
//! dream, shepherd and ablate here in-process; canary-tasks, canary-source-why and canary-retire
//! are what fleet-triage asks until it is ported (P23). The logic lives in its domain module; an
//! arm here reads the flags and stdin and prints.

use super::{
    first_at, flags_only, known_flags, need, print, print_lines, rows_at, stdin_value,
    stdin_values, text_of, values_of, whole, Call, Fail,
};
use crate::bench::canary_cmd::{read_tasks, retire, source_why, task_files};
use crate::bench::chain_local::{self as chain, Local};
use crate::bench::kpi_logs::{self, CloseStart};
use crate::bench::{
    canary as can, forecast, items, kpi, outcomes, prio, prom, review, sample, scorecard,
};
use crate::bench::{vals, waits};
use crate::json::{self, Value};

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "epic-freeze" => epics(c, forecast::epic_freeze)?,
        "epic-score" => epics(c, forecast::epic_score)?,
        "baseline-pick" => baseline_pick(c)?,
        "canary-verdict" => canary_verdict(c)?,
        "kpi-past" => {
            flags_only(c, &[])?;
            let past = kpi::past(&stdin_value()?).map_err(Fail::Read)?;
            print(&past)?;
            if !past.is_empty() {
                return Err(Fail::No);
            }
        }
        "kv-json" => {
            flags_only(c, &[])?;
            print(&(vals::kv_json(&text_of(None)?).to_pretty() + "\n"))?;
        }
        "section-cfg" => section_cfg(c)?,
        "review-start" => review_start(c)?,
        "waits" => waits_op(c)?,
        "close-start" => close_start(c)?,
        "trainee-days" => {
            flags_only(c, &["--now", "--lanes", "--floor"])?;
            let read = |f| Ok::<_, Fail>(lossy(need(c, f)?).unwrap_or_default());
            let (lanes, floor) = (read("--lanes")?, read("--floor")?);
            let now = whole::<i64>(c, "--now")?;
            print(&kpi_logs::trainee_days(
                now,
                &text_of(None)?,
                &lanes,
                &floor,
            ))?;
        }
        "vitals" => {
            flags_only(c, &["--spec", "--form"])?;
            let rows = prom::vital_rows(need(c, "--spec")?, &stdin_value()?).map_err(Fail::Read)?;
            match c
                .flag("--form")
                .map_or(Ok("json"), |_| form(c, &["json", "table"]))?
            {
                "table" => print(&prom::vitals_table(&rows))?,
                _ => print(&(rows.to_json() + "\n"))?,
            }
        }
        _ => return band1(c),
    }
    Ok(true)
}

/// prio-defaults: the board feed on stdin against the chain record in `--ingest`, as `--form` json
/// (the counts), text (them for a human) or kv (chain_counts' `prio_default=`, `?` when the feed or
/// the record cannot be read). json and text fail when they cannot be read.
fn prio_defaults(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--form", "--ingest", "--gap", "--sample", "--tz"])?;
    let form = c.flag("--form").unwrap_or("json");
    if !matches!(form, "json" | "text" | "kv") {
        return Err(Fail::Usage(format!("--form {form}: json, text or kv")));
    }
    let num = |f: &str| super::real(c, f).map_err(Fail::Usage);
    let (gap, sample, tz) = (num("--gap")?, num("--sample")? as usize, need(c, "--tz")?);
    let ingest = need(c, "--ingest")?;
    let read = || -> Result<Option<Value>, Fail> {
        let log = std::fs::read(ingest).map_err(|e| Fail::Read(format!("{ingest}: {e}")))?;
        let o = prio::origins(&String::from_utf8_lossy(&log), gap).map_err(Fail::Read)?;
        Ok(stdin_values()?
            .iter()
            .find_map(|f| prio::defaults(f, &o, sample, tz)))
    };
    match (form, read()) {
        ("kv", Ok(Some(pd))) => print(&format!("prio_default={}\n", pd.at("total").text())),
        ("kv", _) => print("prio_default=?\n"),
        ("text", Ok(Some(pd))) => print(&chain::prio_text(&pd).map_err(Fail::Read)?),
        (_, Ok(Some(pd))) => print(&(pd.to_json() + "\n")),
        (_, Ok(None)) => Err(Fail::No),
        (_, Err(e)) => Err(e),
    }
}

/// P146's ops, each the jq, awk or sed of one band-1 function whose reads stay bash.
fn band1(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "items-owned" => {
            flags_only(c, &[])?;
            print_lines(&chain::items_owned(&stdin_values()?).map_err(Fail::Read)?)?;
        }
        "prio-defaults" => prio_defaults(c)?,
        "local-figures" => local_figures(c)?,
        "doctor-fails" => doctor_fails(c)?,
        "kv-overlay" => {
            flags_only(c, &["--keys", "--over", "--base"])?;
            let (over, base) = (
                text_of(Some(need(c, "--over")?))?,
                text_of(Some(need(c, "--base")?))?,
            );
            print(&chain::kv_overlay(need(c, "--keys")?, &over, &base))?;
        }
        "queue-view" => queue_view(c)?,
        "canary-tasks" => canary_tasks(c)?,
        "canary-source-why" => canary_source_why(c)?,
        "canary-retire" => canary_retire(c)?,
        "claimed" => {
            flags_only(c, &[])?;
            let rows = stdin_values()?;
            print_lines(
                &rows
                    .into_iter()
                    .filter(scorecard::claimed)
                    .collect::<Vec<_>>(),
            )?;
        }
        "kv-last" => {
            flags_only(c, &["--key"])?;
            match vals::kv_last(&text_of(None)?, need(c, "--key")?) {
                Some(v) => print(v)?,
                None => return Err(Fail::No),
            }
        }
        _ => return band2(c),
    }
    Ok(true)
}

/// P147's ops, each the jq, awk or sed of one band-2 or band-3 function whose reads stay bash.
fn band2(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "sample-rows" => {
            flags_only(c, &["--t", "--holds"])?;
            let holds = json::parse(need(c, "--holds")?)
                .ok_or_else(|| Fail::Usage("sample-rows: --holds is no JSON".into()))?;
            let rows = sample::session_rows(whole(c, "--t")?, &holds, &stdin_values()?);
            print_lines(&rows.map_err(Fail::Read)?)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `--form`, one of `forms`.
fn form<'a>(c: &'a Call, forms: &[&str]) -> Result<&'a str, Fail> {
    let f = need(c, "--form")?;
    match forms.contains(&f) {
        true => Ok(f),
        false => Err(Fail::Usage(format!(
            "{}: --form takes {}",
            c.op,
            forms.join(", ")
        ))),
    }
}

/// queue-view: the `agent-queue list --state all` lines on stdin cut to --states, done ones to
/// those finished on or after --since; the lines kept print even when an item fails the read.
fn queue_view(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--states", "--since"])?;
    let rows = stdin_values()?;
    let (kept, err) = items::queue_view(&rows, need(c, "--states")?, need(c, "--since")?);
    print_lines(&kept)?;
    err.map_or(Ok(()), |e| Err(Fail::Read(e)))
}

/// local-figures: chain_local's lines, from the doctor's last run in --doctor, the dups command
/// --dups-cmd run now (words split on blanks; one that fails reads `?`) and the cost and stock
/// files; a file that cannot be read reads `?`.
fn local_figures(c: &Call) -> Result<(), Fail> {
    let f = [
        "--now",
        "--doctor",
        "--cost",
        "--cost-oldest",
        "--stock",
        "--stock-max-s",
        "--dups-cmd",
    ];
    flags_only(c, &f)?;
    let doctor = lossy(need(c, "--doctor")?);
    let (cost, stock) = (lossy(need(c, "--cost")?), lossy(need(c, "--stock")?));
    let dups = chain::dups(need(c, "--dups-cmd")?);
    print(&chain::local_figures(&Local {
        t: whole(c, "--now")?,
        doctor: doctor.as_deref(),
        cost: cost.as_deref(),
        cost_oldest: whole(c, "--cost-oldest")?,
        dups: dups.as_deref(),
        stock: stock.as_deref(),
        stock_max_s: whole(c, "--stock-max-s")?,
    }))
}

/// doctor-fails: the --file doctor run's FAIL lines that doctor_fail counts, as written; exit 1
/// when it cannot be read.
fn doctor_fails(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--file"])?;
    let text = lossy(need(c, "--file")?).ok_or(Fail::No)?;
    print(
        &chain::doctor_fails(&text)
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
}

/// canary-tasks --dir D [--harvest-dir H] -- [id...]: canary_tasks for fleet-triage, the tasks by
/// id (every task with none) one compact line each; a missing id or a file that is no task ends the
/// read, said, with the tasks read before it printed.
fn canary_tasks(c: &Call) -> Result<(), Fail> {
    known_flags(c, &["--dir", "--harvest-dir"])?;
    let dir = std::path::Path::new(need(c, "--dir")?);
    let harvest = std::path::Path::new(c.flag("--harvest-dir").unwrap_or(""));
    let files = task_files(dir, harvest, &c.words).map_err(|e| {
        eprintln!("fleet-bench: {e}");
        Fail::No
    })?;
    match read_tasks(&files) {
        Ok(out) => print_lines(&out),
        Err((out, e)) => {
            print_lines(&out)?;
            eprintln!("fleet-bench: {e}");
            Err(Fail::No)
        }
    }
}

/// canary-source-why --harnesses F --room CMD --holds JSON -- <harness> <model>: why the harness's
/// source takes no canary of the model now; exit 1 when it does.
fn canary_source_why(c: &Call) -> Result<(), Fail> {
    known_flags(c, &["--harnesses", "--room", "--holds"])?;
    let [h, m] = c.words.as_slice() else {
        return Err(Fail::Usage(
            "canary-source-why: give <harness> <model>".into(),
        ));
    };
    let holds = json::parse(need(c, "--holds")?)
        .ok_or_else(|| Fail::Usage("canary-source-why: --holds is no JSON".into()))?;
    let room: Vec<String> = need(c, "--room")?
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let harnesses = std::path::Path::new(need(c, "--harnesses")?);
    match source_why(harnesses, &room, &holds, h, m) {
        Some(why) => print(&format!("{why}\n")),
        None => Err(Fail::No),
    }
}

/// canary-retire --queue CMD --week W: each queued canary item of an earlier week cancelled; exit 1
/// when the queue is unreadable or a cancel fails, each said.
fn canary_retire(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--queue", "--week"])?;
    let queue: Vec<String> = need(c, "--queue")?
        .split_whitespace()
        .map(str::to_string)
        .collect();
    match retire(&queue, need(c, "--week")?) {
        true => Ok(()),
        false => Err(Fail::No),
    }
}

/// epic-freeze and epic-score: the epics document on stdin, as of --now.
fn epics(c: &Call, f: fn(&Value, i64) -> Result<Vec<Value>, String>) -> Result<(), Fail> {
    flags_only(c, &["--now"])?;
    let t = whole::<i64>(c, "--now")?;
    print_lines(&f(&stdin_value()?, t).map_err(Fail::Read)?)
}

/// baseline-pick: the newest frozen forecast with the label, or the newest of all for `latest`.
fn baseline_pick(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--label"])?;
    let label = need(c, "--label")?;
    let (want, latest) = (Value::Str(label.into()), label == "latest");
    let rows = rows_at(c, "--rows")?;
    match rows
        .into_iter()
        .rev()
        .find(|r| latest || r.at("label") == &want)
    {
        Some(r) => print_lines(&[r]),
        None => Err(Fail::No),
    }
}

/// section-cfg: the bash's `[ -r ]` kept, so a map it cannot open is no sections and a map it
/// cannot parse a fault.
fn section_cfg(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--map"])?;
    let out = match std::fs::File::open(need(c, "--map")?) {
        Ok(_) => review::section_cfg(&first_at(c, "--map")?).map_err(Fail::Read)?,
        Err(_) => Value::Obj(Vec::new()),
    };
    print_lines(&[out])
}

/// review-start over its settings and the pass file, which may not exist yet.
fn review_start(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--win", "--max-days", "--pass"])?;
    let (t, win) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--win")?);
    let days = whole::<i64>(c, "--max-days")?;
    let pass = std::fs::read_to_string(need(c, "--pass")?).unwrap_or_default();
    print(&format!("{}\n", review::review_start(t, win, days, &pass)))
}

/// canary verdict <run> [--json]: the word, or why there is none; `--json` is the run's row
/// (canary::run_row), its reason read from the oracle log under `--logs`.
fn canary_verdict(c: &Call) -> Result<(), Fail> {
    known_flags(c, &["--canary", "--logs"])?;
    let json = c.words.iter().any(|w| w == "--json");
    let words: Vec<&String> = c.words.iter().filter(|w| *w != "--json").collect();
    let run = match words.as_slice() {
        [r] if !r.is_empty() => r.as_str(),
        _ => {
            return Err(Fail::Usage(
                "usage: fleet-bench canary verdict <run> [--json]".into(),
            ))
        }
    };
    let file = need(c, "--canary")?;
    if std::fs::metadata(file).map_or(true, |m| m.len() == 0) {
        eprintln!("fleet-bench: canary verdict: no run is scored yet");
        return Err(Fail::No);
    }
    let rows = values_of(c, "--canary").ok();
    match rows.and_then(|k| kpi::canary_verdict(k, run)) {
        Some((v, _)) if !json => print(&format!("{v}\n")),
        Some((v, g)) => {
            // run names a scored run, so it is a file name canary score wrote, never a path
            let log = c
                .flag("--logs")
                .filter(|_| !run.contains('/'))
                .and_then(|d| oracle_log(&std::path::Path::new(d).join(format!("{run}.log"))));
            print_lines(&[can::run_row(v, &g, log.as_deref())])
        }
        None => {
            eprintln!("fleet-bench: canary verdict: {run} has no score");
            Err(Fail::No)
        }
    }
}

/// How much of an oracle log `canary verdict --json` reads. measured: the largest of 1270 logs
/// was 11.6 KB (2026-12-20), so this only bounds a runaway one.
const ORACLE_LOG_MAX: u64 = 1 << 20; // mechanism: a bound on a runaway file, no operator choice

/// An oracle log's text, a bad byte read as U+FFFD (a test may print any), None when it is gone.
fn oracle_log(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut bytes = vec![];
    std::fs::File::open(path)
        .and_then(|f| f.take(ORACLE_LOG_MAX).read_to_end(&mut bytes))
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// waits: the job archive's runs and the run ledger (each its first value, none read as []).
fn waits_op(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &["--to", "--job", "--repo", "--jobs", "--runs", "--json"],
    )?;
    let first = |f| -> Result<Value, Fail> {
        Ok(values_of(c, f)?
            .into_iter()
            .next()
            .unwrap_or(Value::Arr(Vec::new())))
    };
    let (jobs, runs) = (first("--jobs")?, first("--runs")?);
    let d = waits::waits(
        &jobs,
        &runs,
        whole(c, "--to")?,
        need(c, "--job")?,
        need(c, "--repo")?,
    );
    match c.flag("--json") {
        Some(_) => print(&(d.to_json() + "\n")),
        None => print(&waits::waits_text(&d)),
    }
}

/// close-start: the room log and the done and active items, as of --now.
fn close_start(c: &Call) -> Result<(), Fail> {
    let f = [
        "--now", "--since", "--ten", "--look", "--room", "--done", "--act",
    ];
    flags_only(c, &f)?;
    let ten = match need(c, "--ten")? {
        "" => None,
        _ => Some(whole::<i64>(c, "--ten")?),
    };
    let (room, done, act) = (
        values_of(c, "--room")?,
        values_of(c, "--done")?,
        values_of(c, "--act")?,
    );
    let v = kpi_logs::close_start(&CloseStart {
        t: whole(c, "--now")?,
        since: whole(c, "--since")?,
        ten,
        look: whole(c, "--look")?,
        room: &room,
        done: &done,
        act: &act,
    });
    print(&(v.to_json() + "\n"))
}

/// canary dream, shepherd and ablate: the verb's own words after `--`, refused as the bash refused
/// them (exit 2), and the verb's exit code. A note goes to stderr as `say` wrote it.
pub(super) fn canary(c: &Call) -> Result<i32, Fail> {
    let verb = c.op.trim_start_matches("canary-");
    let say = |m: &str, code: i32| {
        eprintln!("fleet-bench: canary {verb}: {m}");
        Ok(code)
    };
    let usage = |more: &str| {
        eprintln!("fleet-bench: usage: fleet-bench canary {verb} {more}[--json]");
        Ok(2)
    };
    if verb == "ablate" {
        known_flags(c, &["--ablation", "--canary"])?;
        return match c.words.first().map(String::as_str) {
            None | Some("") => ablate(c, false, say),
            Some("--json") => ablate(c, true, say),
            Some(_) => usage(""),
        };
    }
    let (mut days, mut json) = (if verb == "dream" { 14 } else { 7 }, false);
    let mut w = c.words.iter().map(String::as_str);
    while let Some(a) = w.next() {
        match a {
            "--days" => {
                let d = w.next().unwrap_or("");
                let ok = d.starts_with(|c: char| ('1'..='9').contains(&c))
                    && d.bytes().all(|b| b.is_ascii_digit());
                match d.parse::<i64>() {
                    Ok(n) if ok && n <= 36500 => days = n,
                    _ => return say("--days takes a whole number", 2),
                }
            }
            "--json" => json = true,
            _ => return usage("[--days N] "),
        }
    }
    let ago = whole::<i64>(c, "--now")? - days * 86400;
    match verb {
        "dream" => dream(c, ago, json, say),
        _ => shepherd(c, ago, days, json, say),
    }
}

/// canary dream over the sweeps since `ago`: no trial.tsv yet is a note and exit 0.
fn dream(
    c: &Call,
    ago: i64,
    json: bool,
    say: impl Fn(&str, i32) -> Result<i32, Fail>,
) -> Result<i32, Fail> {
    known_flags(c, &["--trial", "--tokens-dir", "--live", "--now"])?;
    let trial = need(c, "--trial")?;
    let Some(text) = lossy(trial) else {
        return say(&format!("no sweeps recorded yet ({trial})"), 0);
    };
    let since = crate::clock::utc_z(ago)[..10].to_string();
    let (snap, warn) = can::snapshots(need(c, "--tokens-dir")?, &since);
    let live = lossy(need(c, "--live")?)
        .and_then(|t| json::parse(&t))
        .map_or(Vec::new(), |d| can::cost_rows(&d));
    for f in warn {
        say(&format!("unreadable snapshot {f}, its day has no cost"), 0)?;
    }
    let rows = can::dream(&text, &since, &snap, &live);
    out(&rows, json, can::dream_line).map(|()| 0)
}

/// canary shepherd over the passes since `ago`: no passes.tsv is exit 1.
fn shepherd(
    c: &Call,
    ago: i64,
    days: i64,
    json: bool,
    say: impl Fn(&str, i32) -> Result<i32, Fail>,
) -> Result<i32, Fail> {
    known_flags(c, &["--passes", "--now"])?;
    let passes = need(c, "--passes")?;
    let Some(text) = lossy(passes) else {
        return say(&format!("no {passes}"), 1);
    };
    let since = crate::clock::utc_z(ago)[..16].replacen('T', " ", 1);
    match can::shepherd(&text, &since, days) {
        Ok(rows) => out(&rows, json, can::shepherd_line).map(|()| 0),
        Err(e) => say(&e, 1),
    }
}

/// A canary verb's rows: one compact line each, or each row's text line.
fn out(rows: &[Value], json: bool, line: fn(&Value) -> String) -> Result<(), Fail> {
    if json {
        print_lines(rows)
    } else {
        print(&rows.iter().map(line).collect::<String>())
    }
}

/// canary ablate over the registered task set and the score rows.
fn ablate(c: &Call, json: bool, say: impl Fn(&str, i32) -> Result<i32, Fail>) -> Result<i32, Fail> {
    let path = need(c, "--ablation")?;
    let Some(text) = lossy(path) else {
        return say(&format!("no task set at {path}"), 2);
    };
    let Some(cfg) = json::parse(&text).filter(can::ablation_ok) else {
        return say(&format!("{path} needs tasks, reps and min_gain_pts"), 2);
    };
    let v = can::ablate(&cfg, values_of(c, "--canary")?);
    print(&if json {
        v.to_pretty() + "\n"
    } else {
        can::ablate_text(&v)
    })?;
    Ok(0)
}

/// A file's text, a bad byte read as U+FFFD as jq reads it; none when it cannot be read.
fn lossy(p: &str) -> Option<String> {
    outcomes::read(std::path::Path::new(p)).ok()
}
