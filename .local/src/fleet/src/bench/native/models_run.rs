//! `fleet-bench models [--by class,role,lane] [--json]` and `fleet-bench effect <T | owner/repo#N>
//! [--days N] [--compare C] [--json]`, with the gathers they and the scorecard share:
//!
//! - `models-read --now T [--by LIST] [--read-cache DIR]`: models_json's object, one line; exit 1
//!   when the queue, the outcomes or the run-type profiles cannot be read.
//! - `models-section --now T [--by LIST] [--read-cache DIR]`: the scorecard's "## Models" section.
//! - `unrecorded-read --now T [--read-cache DIR]`: unrecorded_model_share's object over the 7d and
//!   28d models windows (`{}` when the run-type profiles are unreadable).
//!
//! The counting is `bench::models` (store `models-json`, `models-table`, `unrecorded-kpi`); this is
//! what feeds it: the done items cut to what the report reads, the newest outcome rows, the CI rows,
//! the run log and the sources' sessions. `effect` feeds `kpi-effect` the same outcome, CI, canary and
//! token rows the KPIs read (`kpi_rows`).

use super::io::{self, Cache, Temp};
use super::{conf, models_text, reads, review};
use crate::ask::sys::{run, Opt};
use crate::bench::{canary_cmd, models};
use crate::call::{strs, Call};
use crate::clock;
use crate::json::{self, Value};
use std::fs;
use std::path::Path;

const OPS: [&str; 3] = ["models-read", "models-section", "unrecorded-read"];

/// The fields models_json reads of a done item: each item is cut to them before it is held.
const ITEM_FIELDS: [&str; 14] = [
    "slug",
    "model",
    "harness",
    "agent",
    "outcome",
    "end_reason",
    "finished",
    "sessions",
    "lane_run",
    "gateway_cost_usd",
    "review_fix",
    "pr",
    "prs",
    "canary",
];

fn has_role(by: &str) -> bool {
    by.split(',').any(|d| d == "role")
}

/// `--by`'s comma list as the one order the table's columns take (class, role, lane); None for an
/// empty list, an unknown word or a repeat.
fn by_dims(list: &str) -> Option<String> {
    let words: Vec<&str> = list.split(',').collect();
    if list.is_empty()
        || words
            .iter()
            .any(|w| !matches!(*w, "class" | "role" | "lane"))
    {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    if !words.iter().all(|w| seen.insert(*w)) {
        return None;
    }
    let ordered: Vec<&str> = ["class", "role", "lane"]
        .into_iter()
        .filter(|d| words.contains(d))
        .collect();
    Some(ordered.join(","))
}

/// The done items models_json reads, one line each, then `{"ok":true}`: the queue's done items
/// since the older of the two windows, each cut to [`ITEM_FIELDS`] with its canary mode decided
/// first (the mode reader may read any field), and one older than the queue window kept only when
/// landed (escaped); with role every item names its role to the runs of the window, so all stay. A
/// queue read that failed is no items. Memory follows the window, not the stores (ar-9434).
fn items_cut(now: i64, days: i64, by: &str, cache: &Cache) -> Result<String, String> {
    let esc = conf::escape_days();
    let (qday, eday) = (
        clock::local_day(now - days * 86400),
        clock::local_day(now - esc * 86400),
    );
    let since = if qday < eday { &qday } else { &eday };
    let qs = day_start(&qday)?;
    let mut argv = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    argv.extend(strs(&["--keys", conf::DONE_KEYS_MODELS, "--since", since]));
    let (_, text) = cache.read(&argv);
    let keep_all = has_role(by);
    let kept: String = json::values(&text)
        .into_iter()
        .filter(|v| {
            keep_all
                || v.at("outcome").as_str() == Some("landed")
                || match v.at("finished") {
                    Value::Null => true,
                    f => f.as_str().and_then(clock::epoch).is_some_and(|e| e >= qs),
                }
        })
        .map(|v| v.to_json() + "\n")
        .collect();
    let rt = run_types_file();
    let (rc, tagged) = io::store(
        &strs(&["mode-annotate", "--run-types", &rt, "--mode", "canary"]),
        kept.as_bytes(),
    );
    if rc != 0 {
        return Err("models: the queue item cut failed".into());
    }
    let mut out: String = json::values(&tagged)
        .iter()
        .map(|v| v.fields(&ITEM_FIELDS).to_json() + "\n")
        .collect();
    out.push_str("{\"ok\":true}\n");
    Ok(out)
}

/// The epoch of the local midnight that opens `day` (`date -d DAY +%s`).
fn day_start(day: &str) -> Result<i64, String> {
    clock::local_epoch(&format!("{day}T00:00")).ok_or_else(|| format!("cannot read the day {day}"))
}

fn run_types_file() -> String {
    crate::dispatch::sys::run_types()
}

/// The newest outcome row of each session, cut to what models_json reads (core.sh outcomes_latest).
fn outcomes_latest() -> Result<String, String> {
    let dir = conf::outcomes_dir()?;
    let (rc, newest) = io::store(
        &strs(&["outcomes-newest", "--dir", &dir.display().to_string()]),
        b"",
    );
    if rc != 0 {
        return Err("the outcome store is unreadable".into());
    }
    match io::store(&strs(&["outcomes-latest"]), newest.as_bytes()) {
        (0, text) => Ok(text),
        _ => Err("the outcome rows are unreadable".into()),
    }
}

/// The newest outcome row of each session, whole (core.sh outcomes_newest).
fn outcomes_newest() -> String {
    let Ok(dir) = conf::outcomes_dir() else {
        return String::new();
    };
    io::store(
        &strs(&["outcomes-newest", "--dir", &dir.display().to_string()]),
        b"",
    )
    .1
}

/// The PR-CI rows a session claims, one a line (core.sh ci_claimed); a repo with sections also
/// holds every other merged PR, and only `sections` and the review itself read those.
pub(super) fn ci_claimed(ci: &Path) -> String {
    let Ok(text) = fs::read_to_string(ci) else {
        return String::new();
    };
    json::values(&text)
        .into_iter()
        .filter(|v| v.at("session_id").as_str().is_some_and(|s| !s.is_empty()))
        .map(|v| v.to_json() + "\n")
        .collect()
}

fn ci_path() -> Result<std::path::PathBuf, String> {
    Ok(conf::bench_dir()?.join("pr-ci.jsonl"))
}

/// What `models-json` is called with.
struct ModelsIn<'a> {
    now: i64,
    days: i64,
    esc: i64,
    qday: i64,
    eday: i64,
    by: &'a str,
    rt: String,
    items: String,
    outcomes: String,
    moved: String,
    ci: String,
    sessions: String,
}

/// The argv of store `models-json` for `m`.
fn models_args(m: &ModelsIn) -> Vec<String> {
    let mut args = strs(&["models-json", "--now"]);
    args.extend([
        io::s(m.now),
        "--days".into(),
        io::s(m.days),
        "--escape-days".into(),
        io::s(m.esc),
        "--qday".into(),
        io::s(m.qday),
        "--eday".into(),
        io::s(m.eday),
        "--by".into(),
        m.by.into(),
        "--run-types".into(),
        m.rt.clone(),
        "--items".into(),
        m.items.clone(),
        "--outcomes".into(),
        m.outcomes.clone(),
        "--calls".into(),
        conf::calls(),
        "--moved".into(),
        m.moved.clone(),
        "--lane-log".into(),
        conf::lane_log(),
        "--voids".into(),
        conf::lane_voids(),
        "--ci".into(),
        m.ci.clone(),
        "--sessions".into(),
        m.sessions.clone(),
    ]);
    args
}

/// models_json's object for the last `days` days, one line. `sessions` is the cache to read the
/// sources' sessions through; None reads none, for a caller that counts items only.
fn models_json(
    now: i64,
    days: i64,
    by: &str,
    sessions: Option<&Cache>,
    cache: &Cache,
) -> Result<String, String> {
    let rt = run_types_file();
    crate::runtypes::RunTypes::load(&rt).map_err(|e| format!("run-types: {e}"))?;
    models::RunTypes::load(std::path::Path::new(&rt)).map_err(|e| format!("run-types: {e}"))?;
    let esc = conf::escape_days();
    let (qday, eday) = (
        clock::local_day(now - days * 86400),
        clock::local_day(now - esc * 86400),
    );
    let items = Temp::new(items_cut(now, days, by, cache)?.as_bytes())?;
    let outcomes = Temp::new(outcomes_latest()?.as_bytes())?;
    let ci = Temp::new(fs::read(ci_path()?).unwrap_or_default().as_slice())?;
    let sess = match sessions {
        Some(c) => {
            // unreadable sources leave the points columns empty, as the bash did
            let attr = reads::source_attr(now, c)
                .ok()
                .and_then(|t| json::parse(&t))
                .map_or(Value::Null, |v| v.at("sessions").clone());
            match attr {
                Value::Null => "{}\n".to_string(),
                v => v.to_json() + "\n",
            }
        }
        None => "{}\n".to_string(),
    };
    let sess = Temp::new(sess.as_bytes())?;
    let moved = match io::store_quiet(&strs(&["ci-moved"]), b"") {
        (0, m) if !m.trim().is_empty() => m.trim().to_string(),
        _ => "{}".to_string(),
    };
    let args = models_args(&ModelsIn {
        now,
        days,
        esc,
        qday: day_start(&qday)?,
        eday: day_start(&eday)?,
        by,
        rt,
        items: items.arg(),
        outcomes: outcomes.arg(),
        moved,
        ci: ci.arg(),
        sessions: sess.arg(),
    });
    match io::store(&args, b"") {
        (0, j) => Ok(j.trim_end_matches('\n').to_string() + "\n"),
        _ => Err("the queue, the outcomes or the run-type profiles are unreadable".into()),
    }
}

/// unrecorded_model_share's object: the 7d models report's `unrecorded` pairing over every pairing
/// in each window, held by `unrecorded_model_share_max` (ar-10437). It counts items only, so it
/// reads no sources.
fn unrecorded(now: i64, cache: &Cache) -> String {
    if crate::runtypes::RunTypes::load(&run_types_file()).is_err() {
        return "{}\n".into();
    }
    let days = conf::whole("BENCH_QUEUE_DAYS").unwrap_or(7);
    let narrow = models_json(now, days, "", None, cache).unwrap_or_default();
    let wide = models_json(now, 28, "", None, cache).unwrap_or_default();
    let Ok(f) = Temp::new(wide.as_bytes()) else {
        return "{}\n".into();
    };
    match io::store_quiet(
        &strs(&["unrecorded-kpi", "--wide", &f.arg()]),
        narrow.as_bytes(),
    ) {
        (0, j) => j,
        _ => "{}\n".into(),
    }
}

/// The "## Models" section: its prose, then the table `models-table` renders from `j`.
/// The second answer says whether the report could be read; the text says so either way.
fn section(now: i64, by: &str, cache: &Cache) -> (String, bool) {
    let days = conf::whole("BENCH_QUEUE_DAYS").unwrap_or(7);
    let esc = conf::escape_days();
    let mut o = format!("## Models\n\n{}\n\n", models_text::intro(days));
    let j = match models_json(now, days, by, Some(cache), cache) {
        Ok(j) => j,
        Err(_) => {
            o.push_str("- models: ? (queue, outcomes or run-type profiles unreadable)\n");
            return (o, false);
        }
    };
    let mut cols = String::new();
    let split = |w: &str| by.split(',').any(|d| d == w);
    if split("class") {
        o.push_str(&format!("{}\n\n", models_text::class_note()));
        cols.push_str("Class | ");
    }
    if split("role") {
        o.push_str(&format!("{}\n\n", models_text::role_note()));
        cols.push_str("Role | ");
    }
    if split("lane") {
        o.push_str(&format!("{}\n\n", models_text::lane_note()));
        cols.push_str("Lane | ");
    }
    let unrated = unrated_ends().join(", ");
    o.push_str(&format!("{}\n\n", models_text::unrated_note(&unrated)));
    o.push_str(&format!("{}\n\n", models_text::interval_note()));
    o.push_str(&format!("{}\n\n", models_text::escaped_note(esc)));
    let (redo_h, runs_h) = if split("class") {
        ("", "")
    } else if split("role") {
        ("Redo | ", "Runs | ")
    } else {
        ("Redo | ", "")
    };
    let hdr = format!("{cols}Model | Run type | {runs_h}Done | Canary | Returned | Landed | No PR | Unrated | Rate | Failed | {redo_h}First attempt | Escaped per landed | Cost | Per PR | Source | CI red | First pass | Points | Points per PR");
    let cells = hdr.split('|').count();
    o.push_str(&format!("| {hdr} |\n|{}|\n", vec!["---"; cells].join("|")));
    match json::parse(&j).map(|v| models::table(&v, by)) {
        Some(Ok(t)) => o.push_str(&t),
        _ => o.push_str("- models: ? (the models table does not read)\n"),
    }
    (o, true)
}

/// UNRATED_ENDS (lib/end-reasons.conf), the ends that say nothing about the model.
fn unrated_ends() -> Vec<String> {
    canary_cmd::unrated_ends().unwrap_or_default()
}

/// `fleet-bench models [--by class,role,lane] [--json]`.
pub fn models_verb(args: &[String]) -> i32 {
    let (mut by, mut json) = (String::new(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--by" => {
                match by_dims(it.next().map_or("", String::as_str)) {
                    Some(b) => by = b,
                    None => {
                        io::say("models: --by takes class, role, lane or a comma list of them, each once");
                        return 2;
                    }
                }
            }
            _ => {
                io::say("usage: fleet-bench models [--by class,role,lane] [--json]");
                return 2;
            }
        }
    }
    let Ok(cache) = super::verbs::cache() else {
        return 1;
    };
    let now = io::now();
    if json {
        return match models_json(now, days(), &by, Some(&cache), &cache) {
            Ok(j) => {
                io::out(&j);
                0
            }
            Err(e) => {
                let named = e.starts_with("run-types:");
                io::say(if named {
                    &e
                } else {
                    "the queue, the outcomes or the run-type profiles are unreadable"
                });
                1
            }
        };
    }
    let (text, readable) = section(now, &by, &cache);
    if !readable {
        io::say("the queue, the outcomes or the run-type profiles are unreadable");
        return 1;
    }
    let body: Vec<&str> = text.lines().skip(4).collect();
    io::out(&(body.join("\n") + "\n"));
    0
}

fn days() -> i64 {
    conf::whole("BENCH_QUEUE_DAYS").unwrap_or(7)
}

/// Seconds since the epoch of the merge time of `reference` (`owner/repo#N`), read from its forge.
fn merged_at(reference: &str) -> Result<i64, i32> {
    let forge = review::tool("forge-pr");
    let dir = run(
        &[&forge, "dir", reference],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    let dir = dir.out.trim_end_matches('\n').to_string();
    let view = run(
        &[
            &forge,
            "view",
            reference,
            &dir,
            "mergedAt",
            ".mergedAt // \"\"",
        ],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !view.ok() {
        io::say(&format!("effect: cannot read {reference} from its forge"));
        return Err(1);
    }
    let info = view.out.trim_end_matches('\n');
    if info.is_empty() {
        io::say(&format!("effect: {reference} is not merged"));
        return Err(1);
    }
    clock::epoch(info)
        .or_else(|| clock::epoch_of(info))
        .ok_or_else(|| {
            io::say(&format!(
                "effect: cannot read the time {info:?} of {reference}"
            ));
            1
        })
}

/// One token snapshot cut to the token KPIs' inputs.
fn token_row(v: &Value) -> Value {
    let sessions: Vec<f64> = v
        .at("by_kind")
        .entries()
        .iter()
        .map(|(_, k)| k)
        .chain(v.at("by_kind").items())
        .filter_map(|k| k.at("sessions").as_f64())
        .collect();
    let sessions = if sessions.is_empty() {
        Value::Null
    } else {
        Value::Num(sessions.iter().sum())
    };
    let totals = match v.at("totals") {
        t if t.truthy() => t.clone(),
        _ => Value::Obj(vec![]),
    };
    let row = Value::obj(vec![
        ("date", v.at("date").clone()),
        ("merged_prs", v.at("merged_prs").clone()),
        ("compactions", v.at("compactions").clone()),
        ("hand_to_compact", v.at("hand_to_compact").clone()),
        ("context_split", v.at("context_split").clone()),
        ("reads", v.at("reads").clone()),
        ("start_context_median", v.at("start_context_median").clone()),
        ("sessions", sessions),
        (
            "totals",
            totals.fields(&[
                "responses",
                "context",
                "cache_write",
                "tool_chars",
                "tool_calls",
            ]),
        ),
    ]);
    row
}

/// The nightly token-usage snapshots cut to the token KPIs' inputs, one a line (core kpi_tokens).
pub(super) fn kpi_tokens() -> String {
    let Ok(dir) = conf::tokens_dir() else {
        return String::new();
    };
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.is_ascii() && n.len() == 15 && n.ends_with(".json") && clock::day_shape(&n[..10])
            })
        })
        .collect();
    files.sort();
    let mut out = String::new();
    for f in files {
        let Some(v) = fs::read_to_string(&f).ok().and_then(|t| json::parse(&t)) else {
            continue;
        };
        let row = token_row(&v);
        out.push_str(&(row.to_json() + "\n"));
    }
    out
}

/// What `effect` was asked: the change, its time, the control time and the window.
struct EffectPlan {
    reference: String,
    json_out: bool,
    t: i64,
    cmp: i64,
    days: i64,
}

/// The time of the change `reference` names: a PR's merge, or a time given as is.
fn change_time(reference: &str) -> Result<i64, i32> {
    if reference.contains('/')
        && reference
            .split_once('/')
            .is_some_and(|(_, r)| r.contains('#'))
    {
        merged_at(reference)
    } else if reference.len() <= 9
        && !reference.is_empty()
        && reference.bytes().all(|b| b.is_ascii_digit())
    {
        io::say(&format!(
            "effect: {reference} reads as a PR number; give it as owner/repo#{reference}"
        ));
        Err(2)
    } else {
        io::epoch(reference).ok_or_else(|| {
            io::say(&format!("effect: cannot read the time {reference}"));
            2
        })
    }
}

/// The control time: `compare`, or `days` before `t`; it must lie a whole window from `t`.
fn compare_time(compare: &str, t: i64, days: i64) -> Result<i64, i32> {
    let want = if compare.is_empty() {
        io::s(t - days * 86400)
    } else {
        compare.to_string()
    };
    let Some(cmp) = io::epoch(&want) else {
        io::say(&format!(
            "effect: cannot read the compare time {}",
            if compare.is_empty() {
                format!("T - {days} days")
            } else {
                compare.to_string()
            }
        ));
        return Err(2);
    };
    if (cmp - t).abs() < days * 86400 {
        io::say(&format!(
            "effect: --compare must be {days} days or more from the change"
        ));
        return Err(2);
    }
    Ok(cmp)
}

/// `effect`'s arguments read and checked; Err is the exit code, its message already said.
fn effect_plan(args: &[String]) -> Result<EffectPlan, i32> {
    let use_ = "usage: fleet-bench effect <T | owner/repo#N> [--days N] [--compare C] [--json]";
    let (mut reference, mut json_out) = (String::new(), false);
    let (mut days, mut compare) = (conf::get("BENCH_EFFECT_DAYS"), String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" | "--compare" => {
                let Some(v) = it.next() else {
                    io::say(use_);
                    return Err(2);
                };
                if a == "--days" {
                    days = v.clone();
                } else {
                    compare = v.clone();
                }
            }
            "--json" => json_out = true,
            x if x.starts_with('-') => {
                io::say(use_);
                return Err(2);
            }
            x => reference = x.to_string(),
        }
    }
    if reference.is_empty() {
        io::say(use_);
        return Err(2);
    }
    // the bash's ^[1-9][0-9]*$, capped so days * 86400 cannot overflow
    let Some(days) = Some(days.as_str())
        .filter(|d| d.len() <= 6 && !d.starts_with('0') && d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| d.parse::<i64>().ok())
    else {
        io::say("effect: --days takes a day count");
        return Err(2);
    };
    let t = change_time(&reference)?;
    let cmp = compare_time(&compare, t, days)?;
    Ok(EffectPlan {
        reference,
        json_out,
        t,
        cmp,
        days,
    })
}

/// `fleet-bench effect <T | owner/repo#N> [--days N] [--compare C] [--json]`: what changed after a
/// change landed: each windowed KPI over the N days up to T against the N days after it (the
/// verdicts are `bench::kpi`'s, store `kpi-effect`).
pub fn effect_verb(args: &[String]) -> i32 {
    let plan = match effect_plan(args) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let EffectPlan {
        reference,
        json_out,
        t,
        cmp,
        days,
    } = plan;
    let (Ok(outcomes), Ok(ci), Ok(tokens)) = (
        Temp::new(outcomes_newest().as_bytes()),
        ci_path().and_then(|p| Temp::new(ci_claimed(&p).as_bytes())),
        Temp::new(kpi_tokens().as_bytes()),
    ) else {
        return 1;
    };
    let canary = canary_rows();
    let mut a = strs(&["kpi-effect", "--outcomes"]);
    a.extend([
        outcomes.arg(),
        "--ci".into(),
        ci.arg(),
        "--canary".into(),
        canary,
        "--tokens".into(),
        tokens.arg(),
        "--ref".into(),
        reference,
        "--at".into(),
        io::s(t),
        "--compare".into(),
        io::s(cmp),
        "--days".into(),
        io::s(days),
        "--now".into(),
        io::s(io::now()),
        "--flat".into(),
        conf::get("BENCH_EFFECT_FLAT"),
    ]);
    if !json_out {
        a.push("--text".into());
    }
    let (rc, text) = io::store(&a, b"");
    io::out(&text);
    rc
}

/// The canary score rows file, or /dev/null when there are none (kpi.sh kpi_canary).
fn canary_rows() -> String {
    conf::bench_dir()
        .map(|d| d.join("canary.jsonl"))
        .ok()
        .filter(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .map_or("/dev/null".into(), |p| p.display().to_string())
}

pub(super) fn op(c: &Call) -> Option<i32> {
    OPS.contains(&c.op.as_str()).then(|| {
        let r = (|| -> Result<i32, String> {
            let now = crate::call::whole(c, "--now")?;
            let cache = super::ops::cache(c)?;
            let by = c.flag("--by").unwrap_or("");
            match c.op.as_str() {
                "models-read" => {
                    io::out(&models_json(now, days(), by, Some(&cache), &cache)?);
                }
                "models-section" => io::out(&section(now, by, &cache).0),
                _ => io::out(&unrecorded(now, &cache)),
            }
            Ok(0)
        })();
        r.unwrap_or_else(|e| {
            eprintln!("fleet-bench: store: {e}");
            1
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_takes_each_dimension_once_in_column_order() {
        assert_eq!(by_dims("lane,class").as_deref(), Some("class,lane"));
        assert_eq!(by_dims("role").as_deref(), Some("role"));
        assert_eq!(by_dims(""), None);
        assert_eq!(by_dims("role,role"), None);
        assert_eq!(by_dims("model"), None);
    }

    #[test]
    fn the_item_cut_names_the_fields_models_json_reads() {
        let v = json::parse(r#"{"slug":"a","model":"opus","extra":1}"#).unwrap();
        let cut = v.fields(&ITEM_FIELDS).to_json();
        assert!(cut.starts_with(r#"{"slug":"a","model":"opus","harness":null"#));
        assert!(!cut.contains("extra"));
    }
}
