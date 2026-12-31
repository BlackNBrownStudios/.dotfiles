//! What one kind of source answered, in the usage JSON the usage pass (fetch.rs) reads: the Claude plan's
//! rate-limit headers (`ratelimit`), a LiteLLM key or team budget (`budget`), and a Codex sessions
//! dir's rollouts (`codex`, and `refused_since` for its cache).
//!
//! Codex has no usage endpoint, so `codex` reads the plan's rate limits from the newest rollout
//! with a windowed record: every token_count event carries them as of that call. Only the plan's
//! own limit counts (limit_id "codex", or none in older rollouts); Codex also logs records with no
//! window (limit_id "premium"), often last, so each file is read from its end for the newest record
//! with a window, and a line that does not parse (a rollout mid-write) is skipped. Only rollouts
//! written within the week of now are read, newest first, until one has a window: no window
//! outlives a week, so an older reading is unused anyway, and no rollout in the week reads as
//! unused (idle). Rollouts in the week that carry neither a reading nor a refusal read as unread.
//!
//! A run refused at the usage limit ends with error codex_error_info "usage_limit_exceeded" and
//! logs only a windowless record. Every rollout of the week is searched for refusals, since a
//! concurrent run can write after one, and the newest is held against the reading by time: when it
//! is newer, the window that can reset soonest after it (its logged reset, or the refusal plus the
//! window's length when that reset had already passed) reads full and reached until then, and a run
//! after that is the probe. With no reading in the week a refusal holds the shortest window Codex
//! logs (5h); a refusal with no time reads unread.
//!
//! A window is named by its length, never its slot: Plus logs the 5h window as primary and the
//! week as secondary, Pro logs the week as primary and no 5h window at all. Up to 6h is the 5h
//! window and 10000-10200 minutes the week (rollouts log 10080 and 10081); any other length, or
//! none, makes the source unread, so it blocks instead of being paced on a guess. A window whose
//! reset has passed reads as unused, with no reset until a rollout says when.

use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The usage shape every paced source prints.
fn usage(plan: Value, five_hour: Value, seven_day: Value, reached: bool) -> Value {
    Value::obj(vec![
        ("plan", plan),
        ("five_hour", five_hour),
        ("seven_day", seven_day),
        ("paced", Value::Bool(true)),
        ("reached", Value::Bool(reached)),
    ])
}

/// A window with nothing used and no reset known.
fn unused() -> Value {
    Value::obj(vec![
        ("utilization", Value::Num(0.0)),
        ("resets_at", Value::Null),
    ])
}

/// jq's `todate` on a number: its whole seconds as `%Y-%m-%dT%H:%M:%SZ`.
fn todate(t: f64) -> Value {
    Value::Str(clock::utc_z(t as i64))
}

/// jq's `tonumber` on a header value: a JSON number, whitespace around it aside.
fn tonumber(s: &str) -> Option<f64> {
    json::parse(s)?.as_f64()
}

/// The plan's windows from a response's `anthropic-ratelimit-unified-*` headers (any case, `\r`
/// dropped, a repeated header's last value): `{five_hour, seven_day, reached}`, each window's
/// utilization a percent to one decimal (a fraction in the header) and its reset an ISO time, null
/// when its header is absent; reached when the plan refuses calls now. `None` with no weekly window,
/// or a window header that is not a number.
pub fn ratelimit(headers: &str) -> Option<Value> {
    const PREFIX: &str = "anthropic-ratelimit-unified-";
    let mut h: Vec<(String, String)> = Vec::new();
    for line in headers.split('\n') {
        let line = line.replace('\r', "");
        let Some(head) = line.get(..PREFIX.len()) else {
            continue;
        };
        let Some((k, v)) = line[PREFIX.len()..].split_once(':') else {
            continue;
        };
        if head.eq_ignore_ascii_case(PREFIX) && !k.is_empty() {
            let v = v.trim_start_matches(char::is_whitespace);
            h.push((k.to_ascii_lowercase(), v.to_string()));
        }
    }
    let get = |k: String| {
        h.iter()
            .rev()
            .find(|(x, _)| *x == k)
            .map(|(_, v)| v.as_str())
    };
    let win = |w: &str| -> Option<Value> {
        let Some(u) = get(format!("{w}-utilization")) else {
            return Some(Value::Null);
        };
        let resets_at = match get(format!("{w}-reset")) {
            None => Value::Null,
            Some(r) => todate(tonumber(r)?),
        };
        let utilization = Value::Num((tonumber(u)? * 1000.0).round() / 10.0);
        Some(Value::obj(vec![
            ("utilization", utilization),
            ("resets_at", resets_at),
        ]))
    };
    let (five_hour, seven_day) = (win("5h")?, win("7d")?);
    if seven_day == Value::Null {
        return None;
    }
    let reached = get("status".into()) == Some("rejected");
    Some(Value::obj(vec![
        ("five_hour", five_hour),
        ("seven_day", seven_day),
        ("reached", Value::Bool(reached)),
    ]))
}

/// A LiteLLM budget object (spend, max_budget, budget_reset_at) in the usage shape: percent of the
/// budget spent, the reset, no pace line. A `refused` spend (not null) replaces the recorded one,
/// being the number the gateway acts on. `None` for a document the sums cannot be done on: not an
/// object (null reads as an empty one, as jq's `.spend =` makes it one), or a positive budget with
/// no numeric spend.
pub fn budget(info: &Value, refused: &Value) -> Option<Value> {
    if !matches!(info, Value::Obj(_) | Value::Null) {
        return None;
    }
    let spend = if refused.truthy() {
        refused.clone()
    } else {
        info.at("spend").clone()
    };
    let max = info.at("max_budget");
    let utilization = match max {
        Value::Null | Value::Bool(_) => 0.0,
        m => match m.as_f64()? {
            m if m <= 0.0 => 0.0,
            m => spend.as_f64()? / m * 100.0,
        },
    };
    let resets_at = match info.at("budget_reset_at") {
        r if r.truthy() => r.clone(),
        _ => Value::Null,
    };
    Some(Value::obj(vec![
        (
            "seven_day",
            Value::obj(vec![
                ("utilization", Value::Num(utilization)),
                ("resets_at", resets_at),
            ]),
        ),
        ("five_hour", Value::Null),
        ("paced", Value::Bool(false)),
        ("usd_used", spend),
        ("usd_max", max.clone()),
    ]))
}

/// One rollout file: its path and mtime, as `find` lists them (a link's own mtime).
struct Rollout {
    path: PathBuf,
    mtime: SystemTime,
}

fn secs(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Every `rollout-*.jsonl` under `dir`, a link to a dir not followed below `dir` itself; an error
/// for any dir it cannot list, as `find` exits 1 for one.
fn rollouts(dir: &Path, out: &mut Vec<Rollout>) -> std::io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            rollouts(&e.path(), out)?;
            continue;
        }
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.len() >= 14 && name.starts_with("rollout-") && name.ends_with(".jsonl") {
            let mtime = e.metadata()?.modified()?;
            out.push(Rollout {
                path: e.path(),
                mtime,
            });
        }
    }
    Ok(())
}

/// fromdateiso8601 of a record's timestamp, cut to its seconds; `None` for no string or no date.
fn stamp(ts: &Value) -> Option<f64> {
    let head: String = ts.as_str()?.chars().take(19).chain(['Z']).collect();
    clock::from_utc_iso(&head).ok().map(|t| t as f64)
}

/// The newest windowed reading of the plan's own limit in `files` (newest first, each read from
/// its end): its rate_limits and when, the record's timestamp or else its file's mtime. A file
/// that cannot be read ends the search.
fn newest_reading(files: &[Rollout]) -> Option<(Value, f64)> {
    for f in files {
        let Ok(bytes) = fs::read(&f.path) else {
            break;
        };
        let text = String::from_utf8_lossy(&bytes);
        let at_file = secs(f.mtime).floor();
        for line in text.split('\n').rev() {
            if !line.contains("\"rate_limits\"") {
                continue;
            }
            let Some(rec) = json::parse(line) else {
                continue;
            };
            let r = rec.at("payload").at("rate_limits");
            let id = r.at("limit_id");
            let own = !id.truthy() || id.as_str() == Some("codex");
            if own && (r.at("primary").truthy() || r.at("secondary").truthy()) {
                return Some((r.clone(), stamp(rec.at("timestamp")).unwrap_or(at_file)));
            }
        }
    }
    None
}

/// The newest usage_limit_exceeded refusal in a set of rollouts.
enum Refusal {
    None,
    At(f64),
    /// One carries no time (no number completed_at, no timestamp that is a date).
    Undated,
}

/// The one reader of a refusal's record: a task_complete whose error's codex_error_info is
/// "usage_limit_exceeded", dated by its completed_at, else its timestamp. A file that cannot be
/// read is skipped.
fn refusal<'a>(paths: impl Iterator<Item = &'a Path>) -> Refusal {
    let mut newest = Refusal::None;
    for p in paths {
        let Ok(bytes) = fs::read(p) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        for line in text
            .lines()
            .filter(|l| l.contains("\"usage_limit_exceeded\""))
        {
            let Some(rec) = json::parse(line) else {
                continue;
            };
            let payload = rec.at("payload");
            if payload.at("error").at("codex_error_info").as_str() != Some("usage_limit_exceeded") {
                continue;
            }
            let done = payload.at("completed_at");
            let at = match done.truthy() {
                true => done.as_f64(),
                false => stamp(rec.at("timestamp")),
            };
            newest = match (newest, at) {
                (_, None) | (Refusal::Undated, _) => Refusal::Undated,
                (Refusal::At(t), Some(a)) => Refusal::At(t.max(a)),
                (Refusal::None, Some(a)) => Refusal::At(a),
            };
        }
    }
    newest
}

/// A window's name by its length in minutes: `None` for a length the plan does not log.
fn name(w: &Value) -> Option<&'static str> {
    match w.at("window_minutes").as_f64()? {
        m if m <= 360.0 => Some("five_hour"),
        m if (10000.0..=10200.0).contains(&m) => Some("seven_day"),
        _ => None,
    }
}

/// The fullest window of that name, the last of equals.
fn named<'a>(ws: &'a [Value], n: &str) -> Option<&'a Value> {
    ws.iter()
        .filter(|w| name(w) == Some(n))
        .fold(None, |best, w| match best {
            Some(b) if json::cmp(w.at("used_percent"), b.at("used_percent")) == Ordering::Less => {
                Some(b)
            }
            _ => Some(w),
        })
}

/// A rollout window in the usage shape: unused once its reset has passed.
fn win(w: Option<&Value>, now: f64) -> Value {
    let Some(w) = w else { return Value::Null };
    let reset = w.at("resets_at").f();
    if reset <= now {
        return unused();
    }
    Value::obj(vec![
        ("utilization", w.at("used_percent").clone()),
        ("resets_at", todate(reset)),
    ])
}

/// When a window can next reset after a refusal at `t`: its logged reset, else `t` plus its length.
fn after(w: &Value, t: f64) -> f64 {
    match w.at("resets_at").f() {
        reset if reset > t => reset,
        _ => t + w.at("window_minutes").f() * 60.0,
    }
}

/// A reading's windows as usage, the one that resets soonest after a refusal at `t` held full.
fn windows(r: &Value, t: Option<f64>, now: f64, dir: &str) -> Result<Value, String> {
    let ws: Vec<Value> = [r.at("primary"), r.at("secondary")]
        .into_iter()
        .filter(|w| **w != Value::Null)
        .cloned()
        .collect();
    if ws.iter().any(|w| name(w).is_none()) {
        let mins =
            Value::Arr(ws.iter().map(|w| w.at("window_minutes").clone()).collect()).to_json();
        return Err(format!(
            "a window of unknown length {mins} minutes in a rollout under {dir}"
        ));
    }
    let afters: Vec<Option<f64>> = ws.iter().map(|w| t.map(|t| after(w, t))).collect();
    let hold = t.map(|_| {
        afters
            .iter()
            .flatten()
            .copied()
            .fold(f64::INFINITY, f64::min)
    });
    let held: Vec<Value> = ws
        .iter()
        .zip(&afters)
        .map(|(w, a)| match hold {
            Some(h) if *a == Some(h) => {
                let mut w = w.clone();
                w.put("used_percent", Value::Num(100.0));
                w.put("resets_at", Value::Num(h));
                w
            }
            _ => w.clone(),
        })
        .collect();
    let soonest = ws
        .iter()
        .map(|w| w.at("resets_at"))
        .filter(|v| **v != Value::Null)
        .map(Value::f)
        .reduce(f64::min)
        .unwrap_or(0.0);
    let limited = *r.at("rate_limit_reached_type") != Value::Null && soonest > now;
    let reached = limited || hold.is_some_and(|h| h > now);
    let (five, seven) = (
        win(named(&held, "five_hour"), now),
        win(named(&held, "seven_day"), now),
    );
    Ok(usage(r.at("plan_type").clone(), five, seven, reached))
}

/// The Codex plan's usage from the rollouts under `dir` written within `week` seconds before
/// `now` (the module doc). `Err` is the line that says why it is unread.
pub fn codex(dir: &str, now: f64, week: f64) -> Result<Value, String> {
    if !Path::new(dir).is_dir() {
        return Err(format!("no sessions dir {dir}"));
    }
    let mut files = Vec::new();
    rollouts(Path::new(dir), &mut files).map_err(|_| format!("cannot list {dir}"))?;
    files.retain(|f| secs(f.mtime) > now - week);
    if files.is_empty() {
        return Ok(usage(Value::Null, Value::Null, unused(), false));
    }
    files.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| b.path.cmp(&a.path)));
    let reading = newest_reading(&files);
    let refused = match refusal(files.iter().map(|f| f.path.as_path())) {
        Refusal::Undated => return Err(format!("a refusal with no time under {dir}")),
        Refusal::At(t) => Some(t),
        Refusal::None => None,
    };
    // the refusal that came after the reading, if one did
    let t = refused.filter(|&t| reading.as_ref().is_none_or(|(_, at)| t > *at));
    match (reading, t) {
        (Some((r, _)), t) => windows(&r, t, now, dir),
        (None, None) => Err(format!(
            "no reading or refusal in the rollouts of the last week under {dir}"
        )),
        (None, Some(t)) if t + 300.0 * 60.0 > now => {
            Ok(usage(Value::Null, Value::Null, Value::Null, true))
        }
        (None, Some(_)) => Ok(usage(Value::Null, Value::Null, unused(), false)),
    }
}

/// Whether a cached Codex reading is stale: a refusal in a rollout under `dir` written since
/// `cache` is dated at or after the cache, or cannot be dated, so the next start must see the
/// source reached (ar-1120: six starts in two minutes on 2026-11-08 behind a cached reading). An
/// older refusal in such a rollout keeps the cache; a dir or cache that cannot be read drops it.
pub fn refused_since(dir: &Path, cache: &Path) -> bool {
    let Ok(at) = fs::symlink_metadata(cache).and_then(|m| m.modified()) else {
        return true;
    };
    let mut files = Vec::new();
    if rollouts(dir, &mut files).is_err() {
        return true;
    }
    files.retain(|f| f.mtime > at);
    match refusal(files.iter().map(|f| f.path.as_path())) {
        Refusal::None => false,
        Refusal::Undated => true,
        Refusal::At(t) => {
            let whole = t >= 0.0 && t.fract() == 0.0 && t < 1e17;
            !whole || t >= secs(at).floor()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};
    use std::time::Duration;

    const NOW: f64 = 1_800_000_000.0;
    const WEEK: f64 = 604_800.0;

    fn touch(p: &Path, t: f64) {
        let at = UNIX_EPOCH + Duration::from_secs(t as u64);
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    fn log(p: &Path, body: &str, t: f64) {
        write(p, body);
        touch(p, t);
    }

    fn reading(week: u32, five: u32, week_reset: f64) -> String {
        format!(
            "{{\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{\"plan_type\":\"plus\",\
             \"primary\":{{\"used_percent\":{five},\"window_minutes\":300,\"resets_at\":{}}},\
             \"secondary\":{{\"used_percent\":{week},\"window_minutes\":10080,\"resets_at\":{week_reset}}},\
             \"rate_limit_reached_type\":null}}}}}}\n",
            NOW + 3600.0
        )
    }

    fn refused_at(t: f64) -> String {
        format!(
            "{{\"timestamp\":\"x\",\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{\"limit_id\":\"premium\",\"primary\":null,\"secondary\":null}}}}}}\n\
             {{\"payload\":{{\"type\":\"task_complete\",\"error\":{{\"codex_error_info\":\"usage_limit_exceeded\"}},\"completed_at\":{t}}}}}\n"
        )
    }

    fn read(dir: &Path) -> Result<String, String> {
        codex(dir.to_str().unwrap(), NOW, WEEK).map(|v| v.to_json())
    }

    #[test]
    fn ratelimit_reads_both_windows_in_any_case_and_needs_the_week() {
        let hdrs = "HTTP/2 200\r\nAnthropic-Ratelimit-Unified-5h-Utilization: 0.123\r\n\
                    anthropic-ratelimit-unified-5h-reset: 1800003600\r\n\
                    anthropic-ratelimit-unified-7d-utilization:0.5\r\n\
                    anthropic-ratelimit-unified-status: rejected\r\n";
        assert_eq!(
            ratelimit(hdrs).unwrap().to_json(),
            "{\"five_hour\":{\"utilization\":12.3,\"resets_at\":\"2027-01-15T09:00:00Z\"},\
             \"seven_day\":{\"utilization\":50,\"resets_at\":null},\"reached\":true}"
        );
        assert_eq!(
            ratelimit("anthropic-ratelimit-unified-5h-utilization: 0.1\n"),
            None
        );
        assert_eq!(
            ratelimit("anthropic-ratelimit-unified-7d-utilization: x\n"),
            None
        );
        assert_eq!(ratelimit(""), None);
    }

    #[test]
    fn ratelimit_with_the_week_alone_has_no_5h_window_and_reads_its_fraction_to_the_point() {
        let got = ratelimit(
            "anthropic-ratelimit-unified-7d-utilization: 0.29\r\n\
             anthropic-ratelimit-unified-7d-reset: 1795208400\r\n",
        )
        .unwrap()
        .to_json();
        assert!(
            got.starts_with("{\"five_hour\":null,\"seven_day\":{\"utilization\":29,"),
            "0.29 is 29, not 28.999: {got}"
        );
        assert!(got.ends_with(",\"reached\":false}"), "{got}");
    }

    #[test]
    fn budget_is_percent_spent_and_a_refused_spend_wins() {
        let info =
            json::parse(r#"{"spend":2.5,"max_budget":10,"budget_reset_at":"2026-12-20"}"#).unwrap();
        assert_eq!(
            budget(&info, &Value::Null).unwrap().to_json(),
            "{\"seven_day\":{\"utilization\":25,\"resets_at\":\"2026-12-20\"},\"five_hour\":null,\
             \"paced\":false,\"usd_used\":2.5,\"usd_max\":10}"
        );
        let out = budget(&info, &Value::Num(10.0)).unwrap();
        assert_eq!(out.at("seven_day").at("utilization").f(), 100.0);
        let free = json::parse(r#"{"spend":null,"max_budget":null}"#).unwrap();
        assert_eq!(
            budget(&free, &Value::Null)
                .unwrap()
                .at("seven_day")
                .at("utilization")
                .f(),
            0.0
        );
        let unspent = json::parse(r#"{"spend":null,"max_budget":5}"#).unwrap();
        assert_eq!(budget(&unspent, &Value::Null), None);
        assert_eq!(budget(&Value::Arr(vec![]), &Value::Null), None);
    }

    #[test]
    fn a_codex_week_whose_reset_has_passed_reads_as_unused() {
        let s = Scratch::new("acct-read-codex-reset");
        log(
            &s.0.join("2026/12/rollout-a.jsonl"),
            &reading(100, 0, NOW - 7200.0),
            NOW - 60.0,
        );
        assert!(read(&s.0)
            .unwrap()
            .contains("\"seven_day\":{\"utilization\":0,\"resets_at\":null}"));
    }

    #[test]
    fn codex_reads_the_newest_windowed_record_from_the_end() {
        let s = Scratch::new("acct-read-codex");
        let premium =
            "{\"payload\":{\"rate_limits\":{\"limit_id\":\"premium\",\"primary\":null}}}\n";
        let old = s.0.join("2026/11/rollout-a.jsonl");
        log(&old, &reading(90, 1, NOW + 7200.0), NOW - 600.0);
        let new = s.0.join("2026/12/rollout-b.jsonl");
        log(
            &new,
            &format!("{}{}torn", reading(40, 10, NOW + 7200.0), premium),
            NOW - 60.0,
        );
        assert_eq!(
            read(&s.0).unwrap(),
            "{\"plan\":\"plus\",\"five_hour\":{\"utilization\":10,\"resets_at\":\"2027-01-15T09:00:00Z\"},\
             \"seven_day\":{\"utilization\":40,\"resets_at\":\"2027-01-15T10:00:00Z\"},\"paced\":true,\"reached\":false}"
        );
        touch(&old, NOW - WEEK);
        touch(&new, NOW - WEEK - 1.0);
        assert!(read(&s.0)
            .unwrap()
            .contains("\"seven_day\":{\"utilization\":0,\"resets_at\":null}"));
        assert_eq!(
            read(&s.0.join("none")).unwrap_err(),
            format!("no sessions dir {}", s.0.join("none").display())
        );
    }

    #[test]
    fn codex_holds_the_window_a_later_refusal_hit() {
        let s = Scratch::new("acct-read-refused");
        log(
            &s.0.join("rollout-a.jsonl"),
            &reading(40, 10, NOW + 7200.0),
            NOW - 600.0,
        );
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW - 300.0),
            NOW - 300.0,
        );
        let out = codex(s.0.to_str().unwrap(), NOW, WEEK).unwrap();
        assert_eq!(out.at("five_hour").at("utilization").f(), 100.0);
        assert_eq!(out.at("seven_day").at("utilization").f(), 40.0);
        assert_eq!(out.at("reached"), &Value::Bool(true));
        // a refusal before the reading is spent
        touch(&s.0.join("rollout-a.jsonl"), NOW - 100.0);
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW - 3000.0),
            NOW - 3000.0,
        );
        let mut a = reading(40, 10, NOW + 7200.0);
        a.insert_str(
            1,
            &format!("\"timestamp\":\"{}\",", clock::utc_z(NOW as i64 - 100)),
        );
        log(&s.0.join("rollout-a.jsonl"), &a, NOW - 100.0);
        assert_eq!(
            codex(s.0.to_str().unwrap(), NOW, WEEK)
                .unwrap()
                .at("reached"),
            &Value::Bool(false)
        );
    }

    #[test]
    fn codex_with_no_reading_lives_on_its_refusals() {
        let s = Scratch::new("acct-read-noreading");
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW - 600.0),
            NOW - 600.0,
        );
        assert_eq!(
            read(&s.0).unwrap(),
            "{\"plan\":null,\"five_hour\":null,\"seven_day\":null,\"paced\":true,\"reached\":true}"
        );
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW - 18060.0),
            NOW - 600.0,
        );
        assert!(read(&s.0).unwrap().ends_with("\"reached\":false}"));
        let undated = "{\"payload\":{\"error\":{\"codex_error_info\":\"usage_limit_exceeded\"}}}\n";
        log(&s.0.join("rollout-c.jsonl"), undated, NOW - 60.0);
        assert!(read(&s.0)
            .unwrap_err()
            .starts_with("a refusal with no time under "));
        fs::remove_file(s.0.join("rollout-c.jsonl")).unwrap();
        log(&s.0.join("rollout-b.jsonl"), "{}\n", NOW - 60.0);
        assert!(read(&s.0)
            .unwrap_err()
            .starts_with("no reading or refusal in the rollouts"));
    }

    #[test]
    fn codex_refuses_a_window_of_unknown_length() {
        let s = Scratch::new("acct-read-length");
        let body = "{\"payload\":{\"rate_limits\":{\"primary\":{\"used_percent\":1,\"window_minutes\":300},\
                    \"secondary\":{\"used_percent\":1}}}}\n";
        log(&s.0.join("rollout-a.jsonl"), body, NOW - 60.0);
        assert!(read(&s.0)
            .unwrap_err()
            .starts_with("a window of unknown length [300,null] minutes"));
    }

    /// One Plus record in a rollout: `primary` and `secondary` are window JSON or `null`.
    fn record(id: &str, primary: &str, secondary: &str) -> String {
        format!(
            "{{\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{\"limit_id\":\"{id}\",\
             \"plan_type\":\"plus\",\"primary\":{primary},\"secondary\":{secondary},\
             \"rate_limit_reached_type\":null}}}}}}\n"
        )
    }

    fn window_of(used: u32, minutes: u32, reset: f64) -> String {
        format!("{{\"used_percent\":{used},\"window_minutes\":{minutes},\"resets_at\":{reset}}}")
    }

    /// The shape of a real Pro rollout (2026-11-09, plan_type prolite): the week is primary and
    /// there is no 5h window.
    fn pro(week: u32, minutes: u32) -> String {
        format!(
            "{{\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{\"limit_id\":\"codex\",\
             \"primary\":{},\"secondary\":null,\"plan_type\":\"prolite\",\
             \"rate_limit_reached_type\":null}}}}}}\n",
            window_of(week, minutes, NOW + 84.0 * 3600.0)
        )
    }

    #[test]
    fn a_window_is_named_by_its_length_never_its_slot() {
        let s = Scratch::new("acct-read-pro");
        let f = s.0.join("rollout-a.jsonl");
        log(&f, &pro(30, 10080), NOW - 60.0);
        let out = codex(s.0.to_str().unwrap(), NOW, WEEK).unwrap();
        assert_eq!(out.at("plan").as_str(), Some("prolite"));
        assert_eq!(out.at("seven_day").at("utilization").f(), 30.0);
        assert_eq!(out.at("five_hour"), &Value::Null);
        // rollouts log the week as 10081 minutes too
        log(&f, &pro(30, 10081), NOW - 60.0);
        assert_eq!(
            codex(s.0.to_str().unwrap(), NOW, WEEK)
                .unwrap()
                .at("seven_day")
                .at("utilization")
                .f(),
            30.0
        );
        // a day is no window the plan logs: unread, never guessed
        log(&f, &pro(30, 1440), NOW - 60.0);
        assert!(read(&s.0)
            .unwrap_err()
            .starts_with("a window of unknown length [1440] minutes"));
        // a Plus record with only its 5h window has no week reading
        let five = window_of(20, 300, NOW + 3600.0);
        log(&f, &record("codex", &five, "null"), NOW - 60.0);
        let out = codex(s.0.to_str().unwrap(), NOW, WEEK).unwrap();
        assert_eq!(out.at("five_hour").at("utilization").f(), 20.0);
        assert_eq!(out.at("seven_day"), &Value::Null);
    }

    #[test]
    fn only_the_plans_own_limit_is_read_past_any_run_of_rollouts_without_it() {
        let s = Scratch::new("acct-read-own");
        let a = s.0.join("2026/11/rollout-a.jsonl");
        // a windowed record of another limit, last in the file, is not the plan's usage
        let premium = record("premium", &window_of(95, 300, NOW + 3600.0), "null");
        log(
            &a,
            &format!("{}{premium}", reading(40, 10, NOW + 7200.0)),
            NOW - 7200.0,
        );
        // nor are 25 newer rollouts that log no window of its own
        for i in 0..25 {
            log(
                &s.0.join(format!("2026/11/rollout-w{i}.jsonl")),
                &record("premium", "null", "null"),
                NOW - 60.0,
            );
        }
        let out = codex(s.0.to_str().unwrap(), NOW, WEEK).unwrap();
        assert_eq!(out.at("seven_day").at("utilization").f(), 40.0);
        assert_eq!(out.at("five_hour").at("utilization").f(), 10.0);
    }

    #[test]
    fn a_refusal_holds_the_window_it_hit_until_that_can_reset() {
        let s = Scratch::new("acct-read-hold");
        let later = NOW + 7200.0;
        log(
            &s.0.join("rollout-a.jsonl"),
            &reading(40, 10, NOW + 84.0 * 3600.0),
            NOW - 7200.0,
        );
        // refused before the 5h window's reset at NOW+1h: read past it, that is spent and unused
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW - 3600.0),
            NOW - 3600.0,
        );
        let out = codex(s.0.to_str().unwrap(), later, WEEK).unwrap();
        assert_eq!(out.at("five_hour").at("utilization").f(), 0.0);
        assert_eq!(out.at("reached"), &Value::Bool(false));
        // refused after that reset: no logged reset follows it, so it holds one 5h window from then
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW + 5400.0),
            NOW + 5400.0,
        );
        let out = codex(s.0.to_str().unwrap(), later, WEEK).unwrap();
        assert_eq!(out.at("five_hour").at("utilization").f(), 100.0);
        assert_eq!(
            out.at("five_hour").at("resets_at"),
            &todate(NOW + 5400.0 + 18000.0)
        );
        assert_eq!(out.at("seven_day").at("utilization").f(), 40.0);
        assert_eq!(out.at("reached"), &Value::Bool(true));
    }

    #[test]
    fn a_pro_refusal_holds_the_week_its_only_window() {
        let s = Scratch::new("acct-read-pro-hold");
        log(&s.0.join("rollout-a.jsonl"), &pro(60, 10080), NOW - 7200.0);
        log(
            &s.0.join("rollout-b.jsonl"),
            &refused_at(NOW - 3600.0),
            NOW - 3600.0,
        );
        let out = codex(s.0.to_str().unwrap(), NOW, WEEK).unwrap();
        assert_eq!(out.at("seven_day").at("utilization").f(), 100.0);
        assert_eq!(out.at("five_hour"), &Value::Null);
        assert_eq!(out.at("reached"), &Value::Bool(true));
    }

    #[test]
    fn a_refusal_in_an_older_file_counts_when_it_is_newer_than_the_reading() {
        // Two concurrent runs: A is refused at NOW-1h and stops; B logged its last reading at
        // NOW-2h and kept writing other events, so its file is the newer one.
        let s = Scratch::new("acct-read-concurrent");
        log(
            &s.0.join("rollout-a.jsonl"),
            &refused_at(NOW - 3600.0),
            NOW - 3600.0,
        );
        let mut b = reading(40, 10, NOW + 84.0 * 3600.0);
        b.insert_str(
            1,
            &format!("\"timestamp\":\"{}\",", clock::utc_z(NOW as i64 - 7200)),
        );
        b.push_str("{\"timestamp\":\"x\",\"payload\":{\"type\":\"agent_message\"}}\n");
        log(&s.0.join("rollout-b.jsonl"), &b, NOW - 600.0);
        let out = codex(s.0.to_str().unwrap(), NOW, WEEK).unwrap();
        assert_eq!(out.at("five_hour").at("utilization").f(), 100.0);
        assert_eq!(out.at("reached"), &Value::Bool(true));
    }

    #[test]
    fn a_sessions_tree_that_cannot_be_listed_is_unread_never_idle() {
        use std::os::unix::fs::PermissionsExt;
        let s = Scratch::new("acct-read-unlisted");
        let d = s.0.join("2026/11");
        log(
            &d.join("rollout-a.jsonl"),
            &reading(40, 10, NOW + 7200.0),
            NOW - 60.0,
        );
        let was = fs::metadata(&d).unwrap().permissions();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o000)).unwrap();
        // root lists any dir, so the check holds only where the mode is enforced
        let enforced = fs::read_dir(&d).is_err();
        let out = read(&s.0);
        fs::set_permissions(&d, was).unwrap();
        if enforced {
            assert_eq!(out.unwrap_err(), format!("cannot list {}", s.0.display()));
        }
    }

    #[test]
    fn a_cache_is_stale_only_behind_a_refusal_dated_after_it() {
        let s = Scratch::new("acct-read-since");
        let cache = s.0.join("codex.json");
        log(&cache, "{}", NOW - 600.0);
        let dir = s.0.join("sessions");
        log(
            &dir.join("rollout-a.jsonl"),
            &reading(1, 1, NOW),
            NOW - 60.0,
        );
        assert!(!refused_since(&dir, &cache), "no refusal");
        log(
            &dir.join("rollout-b.jsonl"),
            &refused_at(NOW - 3600.0),
            NOW - 60.0,
        );
        assert!(
            !refused_since(&dir, &cache),
            "an older refusal in a newer file"
        );
        log(
            &dir.join("rollout-c.jsonl"),
            &refused_at(NOW - 600.0),
            NOW - 60.0,
        );
        assert!(refused_since(&dir, &cache), "dated at the cache");
        log(
            &dir.join("rollout-c.jsonl"),
            &refused_at(NOW - 100.5),
            NOW - 60.0,
        );
        assert!(
            refused_since(&dir, &cache),
            "a time that is no whole number"
        );
        touch(&dir.join("rollout-c.jsonl"), NOW - 700.0);
        log(
            &dir.join("rollout-b.jsonl"),
            &refused_at(NOW - 3600.0),
            NOW - 60.0,
        );
        assert!(
            !refused_since(&dir, &cache),
            "the refusal's file predates the cache"
        );
        assert!(
            refused_since(&s.0.join("none"), &cache),
            "an unreadable dir drops the cache"
        );
    }
}
