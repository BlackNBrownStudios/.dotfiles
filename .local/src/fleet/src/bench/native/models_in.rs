//! What the models report counts, gathered in this process for `bench::models`: the done items
//! cut to the fields it reads and tagged with their canary mode, the newest outcome row of each
//! session it names, the runner calls of a role split, the run log, the CI rows and the moved-repo
//! map. `models_run` renders it.

use super::io::{self, Cache};
use super::{conf, reads};
use crate::bench::{board, live, models, outcomes};
use crate::calls;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashSet;
use std::path::Path;

/// The fields models_json reads of a done item: each item is cut to them before it is held.
pub(super) const ITEM_FIELDS: [&str; 15] = [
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
    "factory",
];

/// What one models report is asked for: the window, the split and where its sessions come from.
pub(super) struct Ask<'a> {
    pub now: i64,
    pub days: i64,
    pub by: &'a str,
    /// The cache to read the sources' sessions through; None reads none, for a caller that counts
    /// items only.
    pub sessions: Option<&'a Cache>,
    pub cache: &'a Cache,
}

fn has_role(by: &str) -> bool {
    by.split(',').any(|d| d == "role")
}

/// models_json's object for `a`, one line.
pub(super) fn models_json(a: &Ask) -> Result<String, String> {
    let rt_file = crate::dispatch::sys::run_types();
    let modes = crate::runtypes::RunTypes::load(&rt_file).map_err(|e| format!("run-types: {e}"))?;
    let rt = models::RunTypes::load(Path::new(&rt_file)).map_err(|e| format!("run-types: {e}"))?;
    let esc = conf::escape_days();
    let (qday, eday) = (
        clock::local_day(a.now - a.days * 86400),
        clock::local_day(a.now - esc * 86400),
    );
    let items = items_cut(a, &modes, &qday, &eday)?;
    let (days, escape_days) = (Value::Num(a.days as f64), Value::Num(esc as f64));
    let (since, calls) = runners(a.by, a.now, &days);
    let subagents = models::subagents_since(a.by, a.now, &days);
    let outcomes = named_outcomes(&items, subagents, since)?;
    let sessions = sessions(a);
    let lane_log =
        crate::lane_runs::so_far(&conf::lane_log()).map_err(|e| format!("lane runs: {e}"))?;
    let voids = crate::outcomes::read(Path::new(&conf::lane_voids())).unwrap_or_default();
    let ci = live::prefix(&conf::bench_dir()?.join("pr-ci.jsonl"));
    let moved = super::reds::ci_moved(&super::reds::Ledger::read());
    let i = models::Inputs {
        rt: &rt,
        items: &items,
        outcomes: &outcomes,
        calls: &calls,
        lane_log: &lane_log,
        voids: &voids,
        ci: &ci,
        moved: &moved,
        sessions: &sessions,
        by: a.by,
        now: a.now,
        days: &days,
        escape_days: &escape_days,
        qday: day_start(&qday)?,
        eday: day_start(&eday)?,
    };
    Ok(models::models_json(&i)?.to_json() + "\n")
}

/// The done items models_json reads: the queue's done items since the older of the two windows,
/// each cut to [`ITEM_FIELDS`] with its canary mode decided first (the mode reader may read any
/// field), and one older than the queue window kept only when landed (escaped); with role every
/// item names its role to the runs of the window, so all stay. A queue read that failed is no
/// items. Memory follows the window, not the stores (ar-9434).
fn items_cut(
    a: &Ask,
    modes: &crate::runtypes::RunTypes,
    qday: &str,
    eday: &str,
) -> Result<Vec<Value>, String> {
    let since = if qday < eday { qday } else { eday };
    let qs = day_start(qday)?;
    let mut argv = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    argv.extend(fleet_base::call::strs(&[
        "--keys",
        conf::DONE_KEYS_MODELS,
        "--since",
        since,
    ]));
    let (_, text) = a.cache.read(&argv);
    let keep_all = has_role(a.by);
    let kept: Vec<Value> = json::values(&text)
        .into_iter()
        .filter(|v| {
            keep_all
                || v.at("outcome").as_str() == Some("landed")
                || match v.at("finished") {
                    Value::Null => true,
                    f => f.as_str().and_then(clock::epoch).is_some_and(|e| e >= qs),
                }
        })
        .collect();
    let kept = Value::Arr(kept);
    let canary: HashSet<usize> = modes
        .mode_indices("canary", &kept)
        .map_err(|e| format!("models: the queue item cut failed: {e}"))?
        .items()
        .iter()
        .filter_map(|i| i.as_f64().map(|i| i as usize))
        .collect();
    Ok(kept
        .items()
        .iter()
        .enumerate()
        .map(|(n, v)| {
            let mut v = v.clone();
            if let Value::Obj(kv) = &mut v {
                json::put_key(kv, "canary", Value::Bool(canary.contains(&n)));
            }
            v.fields(&ITEM_FIELDS)
        })
        .collect())
}

/// The epoch of the local midnight that opens `day` (`date -d DAY +%s`).
fn day_start(day: &str) -> Result<i64, String> {
    clock::local_epoch(&format!("{day}T00:00")).ok_or_else(|| format!("cannot read the day {day}"))
}

/// The newest outcome row of each session, cut to what models_json reads (core.sh
/// outcomes_latest), as `{session_id: row}`: kept to the sessions `items` name and, given
/// `subagents`, to those with a subagent run since it, and given `runners`, to the runner rows
/// updated since it.
fn named_outcomes(
    items: &[Value],
    subagents: Option<i64>,
    runners: Option<i64>,
) -> Result<Value, String> {
    let named: HashSet<&str> = items.iter().flat_map(crate::bench::items::sids).collect();
    let dir = conf::outcomes_dir()?;
    let newest = crate::outcomes::files(&dir)
        .and_then(|f| crate::outcomes::newest(&f, None))
        .map_err(|e| format!("the outcome store is unreadable: {e}"))?;
    let mut kept = Vec::new();
    for text in newest.values() {
        for row in board::values_in(text, "outcomes")? {
            let r = outcomes::latest(&row)?;
            let runner = runners.is_some_and(|since| {
                r.at("agent").truthy()
                    && r.at("updated")
                        .as_str()
                        .and_then(clock::epoch)
                        .is_some_and(|e| e >= since)
            });
            let ran = subagents.is_some_and(|t| models::subagent_runs(&r, t).next().is_some());
            let Some(s) = r
                .at("session_id")
                .as_str()
                .filter(|s| runner || ran || named.contains(s))
                .map(str::to_string)
            else {
                continue;
            };
            kept.push((s, r));
        }
    }
    Ok(Value::Obj(kept))
}

/// What the role split reads of the runners: since when, and the ledger's calls. A class split
/// and one with no role have neither. A ledger read in part is counted, and said on stderr.
fn runners(by: &str, now: i64, days: &Value) -> (Option<i64>, Vec<Value>) {
    let split = |w: &str| by.split(',').any(|b| b == w);
    if !split("role") || split("class") {
        return (None, Vec::new());
    }
    let (calls, why) = calls::made(Path::new(&conf::calls()));
    if let Some(why) = why {
        io::say(&format!("models: the call ledger is partial: {why}"));
    }
    (Some(models::window_start(now, days)), calls)
}

/// source_attr's `.sessions`, `{}` when none are read or the sources cannot be read (the points
/// columns stay empty, as the bash left them).
fn sessions(a: &Ask) -> Value {
    let attr = a
        .sessions
        .and_then(|c| reads::source_attr(a.now, c).ok())
        .and_then(|t| json::parse(&t))
        .map_or(Value::Null, |v| v.at("sessions").clone());
    if attr.truthy() {
        attr
    } else {
        Value::Obj(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_item_cut_names_the_fields_models_json_reads() {
        let v = json::parse(r#"{"slug":"a","model":"opus","extra":1}"#).unwrap();
        let cut = v.fields(&ITEM_FIELDS).to_json();
        assert!(cut.starts_with(r#"{"slug":"a","model":"opus","harness":null"#));
        assert!(!cut.contains("extra"));
    }

    #[test]
    fn role_alone_reads_the_runners_and_class_does_not() {
        assert!(has_role("class,role"));
        assert!(!has_role("class,lane"));
        assert_eq!(
            runners("class,role", 0, &Value::Num(7.0)),
            (None, Vec::new())
        );
        assert_eq!(runners("", 0, &Value::Num(7.0)), (None, Vec::new()));
    }
}
