//! Ops that each replace one fleet-bench bash function whole, its body now one call to the op
//! (bash-callgraph's band 0, plan P144; canary-matrix-md joins them so a matrix cell's mark has
//! one copy), or the jq of one in band 1 whose reads stay bash (plan P145: waits, close-start,
//! trainee-days, vitals; the canary verbs are whole). The logic lives in its domain module; an
//! arm here reads the flags and stdin and prints.

use super::{
    first_at, flags_only, known_flags, need, print, print_lines, rows_at, stdin_value, text_of,
    values_of, whole, Call, Fail,
};
use crate::bench::kpi_logs::{self, CloseStart};
use crate::bench::{canary as can, forecast, kpi, prom, review, vals, waits};
use crate::json::{self, Value};

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "epic-freeze" => epics(c, forecast::epic_freeze)?,
        "epic-score" => epics(c, forecast::epic_score)?,
        "baseline-pick" => baseline_pick(c)?,
        "canary-verdict" => canary_verdict(c)?,
        "canary-matrix-text" => {
            flags_only(c, &[])?;
            print(&kpi::matrix_text(&stdin_value()?))?;
        }
        "canary-matrix-md" => {
            flags_only(c, &[])?;
            print(&kpi::matrix_md(&stdin_value()?))?;
        }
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
            let read = |f| std::fs::read_to_string(need(c, f)?).or(Ok::<_, Fail>(String::new()));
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
            flags_only(c, &["--spec"])?;
            let rows = prom::vital_rows(need(c, "--spec")?, &stdin_value()?).map_err(Fail::Read)?;
            print(&(rows.to_json() + "\n"))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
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

/// canary verdict <run>: the word, or why there is none.
fn canary_verdict(c: &Call) -> Result<(), Fail> {
    known_flags(c, &["--canary"])?;
    let run = match c.words.as_slice() {
        [r] if !r.is_empty() => r,
        _ => {
            return Err(Fail::Usage(
                "usage: fleet-bench canary verdict <run>".into(),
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
        Some(v) => print(&format!("{v}\n")),
        None => {
            eprintln!("fleet-bench: canary verdict: {run} has no score");
            Err(Fail::No)
        }
    }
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
    let Ok(text) = std::fs::read_to_string(trial) else {
        return say(&format!("no sweeps recorded yet ({trial})"), 0);
    };
    let since = crate::clock::utc_z(ago)[..10].to_string();
    let (snap, warn) = snapshots(need(c, "--tokens-dir")?, &since);
    let live = std::fs::read_to_string(need(c, "--live")?)
        .ok()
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
    let Ok(text) = std::fs::read_to_string(passes) else {
        return say(&format!("no {passes}"), 1);
    };
    let since = crate::clock::utc_z(ago)[..16].replacen('T', " ", 1);
    match can::shepherd(&text, &since, &days.to_string()) {
        Ok(rows) => out(&rows, json, can::shepherd_line).map(|()| 0),
        Err(e) => say(&e, 1),
    }
}

/// A canary verb's rows: one compact line each, or each row's text line.
fn out(rows: &[Value], json: bool, line: fn(&Value) -> String) -> Result<(), Fail> {
    match json {
        true => print_lines(rows),
        false => print(&rows.iter().map(line).collect::<String>()),
    }
}

/// The token snapshots (`YYYY-MM-DD.json`) from `since` on, in name order: their fleet_cost rows,
/// and the files that would not parse to a value, each costing its own day only.
fn snapshots(dir: &str, since: &str) -> (Vec<Value>, Vec<String>) {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.retain(|n| {
        let b = n.as_bytes();
        n.len() == 15
            && n.ends_with(".json")
            && [0, 1, 2, 3, 5, 6, 8, 9]
                .iter()
                .all(|&i| b[i].is_ascii_digit())
            && b[4] == b'-'
            && b[7] == b'-'
            && n[..10] >= *since
    });
    names.sort();
    let (mut rows, mut bad) = (Vec::new(), Vec::new());
    for n in names {
        let f = format!("{dir}/{n}");
        match std::fs::read_to_string(&f)
            .ok()
            .and_then(|t| json::parse(&t))
        {
            Some(d) if d.truthy() => rows.extend(can::cost_rows(d.at("fleet_cost"))),
            _ => bad.push(f),
        }
    }
    (rows, bad)
}

/// canary ablate over the registered task set and the score rows.
fn ablate(c: &Call, json: bool, say: impl Fn(&str, i32) -> Result<i32, Fail>) -> Result<i32, Fail> {
    let path = need(c, "--ablation")?;
    let Ok(text) = std::fs::read_to_string(path) else {
        return say(&format!("no task set at {path}"), 2);
    };
    let Some(cfg) = json::parse(&text).filter(can::ablation_ok) else {
        return say(&format!("{path} needs tasks, reps and min_gain_pts"), 2);
    };
    let v = can::ablate(&cfg, values_of(c, "--canary")?);
    print(&match json {
        true => v.to_pretty() + "\n",
        false => can::ablate_text(&v),
    })?;
    Ok(0)
}
