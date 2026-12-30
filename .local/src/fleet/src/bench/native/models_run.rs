//! `fleet-bench models [--by class,role,lane] [--json]` and `fleet-bench effect <T | owner/repo#N>
//! [--days N] [--compare C] [--json]`, with the gathers they and the scorecard share:
//!
//! - `models-read --now T [--by LIST] [--read-cache DIR]`: models_json's object, one line; exit 1
//!   when the queue, the outcomes or the run-type profiles cannot be read (lib/trainee.sh's pairs).
//! - `models-section --now T [--by LIST] [--read-cache DIR]`: the scorecard's "## Models" section.
//!
//! The counting is `bench::models` over what `models_in` gathers; `unrecorded` is
//! `bench::unrecorded`'s share of two of those reports. `effect` hands `bench::kpi`'s effect the
//! same outcome, CI and token rows the KPIs read.

use super::io::{self, Cache, Temp};
use super::{conf, models_in, models_text, review};
use crate::ask::sys::{run, Opt};
use crate::bench::{board, kpi, models};
use crate::call::Call;
use crate::clock;
use crate::json::{self, Value};
use std::fs;
use std::path::Path;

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

/// The newest outcome row of each session, whole (core.sh outcomes_newest).
fn outcomes_newest() -> String {
    let Ok(dir) = conf::outcomes_dir() else {
        return String::new();
    };
    match crate::outcomes::files(&dir).and_then(|f| crate::outcomes::newest(&f, None)) {
        Ok(rows) => rows.into_values().map(|r| r + "\n").collect(),
        Err(e) => {
            io::say(&format!("store: {e}"));
            String::new()
        }
    }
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

/// models_json's object for the last `days` days, one line. `sessions` is the cache to read the
/// sources' sessions through; None reads none, for a caller that counts items only.
fn models_json(
    now: i64,
    days: i64,
    by: &str,
    sessions: Option<&Cache>,
    cache: &Cache,
) -> Result<String, String> {
    models_in::models_json(&models_in::Ask {
        now,
        days,
        by,
        sessions,
        cache,
    })
}

/// unrecorded_model_share's object: the 7d models report's `unrecorded` pairing over every pairing
/// in each window, held by `unrecorded_model_share_max` (ar-10437). It counts items only, so it
/// reads no sources.
pub(super) fn unrecorded(now: i64, cache: &Cache) -> String {
    let days = conf::whole("BENCH_QUEUE_DAYS").unwrap_or(7);
    let read = |d: i64| {
        models_json(now, d, "", None, cache)
            .ok()
            .and_then(|j| json::parse(&j))
    };
    // an unreadable 7d report has no share; an unreadable 28d one reads its 28d value null
    let Some(narrow) = read(days) else {
        return "{}\n".into();
    };
    let wide = read(28).unwrap_or(Value::Null);
    crate::bench::unrecorded::unrecorded_share(&narrow, &wide).to_json() + "\n"
}

/// The "## Models" section: its prose, then the table `models::table` renders from `j`.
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
    crate::dispatch::sys::end_lists()
        .map(|e| e.unrated().to_vec())
        .unwrap_or_default()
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

pub(super) fn days() -> i64 {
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
/// verdicts are `bench::kpi`'s).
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
    let rows = match kpi_values() {
        Ok(r) => r,
        Err(e) => {
            io::say(&format!("effect: {e}"));
            return 1;
        }
    };
    let flat = match conf::get("BENCH_EFFECT_FLAT").trim().parse() {
        Ok(f) => f,
        Err(_) => {
            io::say("effect: BENCH_EFFECT_FLAT is a number");
            return 1;
        }
    };
    let r = kpi::Effect {
        reference,
        at: t,
        compare: cmp,
        days,
        now: io::now(),
        flat,
    }
    .report(&rows);
    io::out(&if json_out {
        r.to_json() + "\n"
    } else {
        kpi::effect_text(&r)
    });
    0
}

/// The rows every KPI reads: the newest outcome row of each session, the claimed CI rows and the
/// token snapshots.
fn kpi_values() -> Result<kpi::Rows, String> {
    let outcomes = board::values_in(&outcomes_newest(), "outcomes")?;
    let ci = json::values(&ci_claimed(&ci_path()?));
    Ok(kpi::Rows::of(outcomes, ci, &conf::tokens_dir()?))
}

/// The rows every KPI op reads, as its flags: the newest outcome row of each session, the claimed CI
/// rows and the token snapshots. The files live as long as this does.
pub(super) struct KpiRows {
    pub args: Vec<String>,
    _files: (Temp, Temp),
}

/// [`KpiRows`] as of now; none when a file cannot be written or the token store is not set.
pub(super) fn kpi_rows() -> Option<KpiRows> {
    let outcomes = Temp::new(outcomes_newest().as_bytes()).ok()?;
    let ci = ci_path()
        .and_then(|p| Temp::new(ci_claimed(&p).as_bytes()))
        .ok()?;
    let tokens = conf::tokens_dir().ok()?;
    let args = vec![
        "--outcomes".into(),
        outcomes.arg(),
        "--ci".into(),
        ci.arg(),
        "--tokens-dir".into(),
        tokens.display().to_string(),
    ];
    Some(KpiRows {
        args,
        _files: (outcomes, ci),
    })
}

pub(super) fn op(c: &Call) -> Option<i32> {
    ["models-read", "models-section"]
        .contains(&c.op.as_str())
        .then(|| {
            let r = (|| -> Result<i32, String> {
                let now = crate::call::whole(c, "--now")?;
                let cache = super::ops::cache(c)?;
                let by = c.flag("--by").unwrap_or("");
                if c.op == "models-read" {
                    io::out(&models_json(now, days(), by, Some(&cache), &cache)?);
                } else {
                    io::out(&section(now, by, &cache).0);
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
}
