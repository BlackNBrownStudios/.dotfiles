//! fleet-bench kpi (lib/kpi.sh gathers its rows): the windowed KPIs over
//! the outcome, CI, canary and token rows the bash gathers. `report` grades them with the live and
//! counted-now KPIs against the thresholds (kpi_json), `table` renders that (kpi_table), `trend` is
//! one 7d row a day (kpi --trend) and `effect` reads the windows either side of a change. Each
//! prints what the jq it replaced printed, byte for byte.
//!
//! `win($t; $d)` is every ratio over the human sessions whose last update fell in the $d days up to
//! $t; older outcome lines have no runner field, and `_runner` is where headless runs are filed. The
//! token KPIs are sums over the nightly token-usage snapshots of the whole days in the window, all
//! sessions (start_context_median is the median of those days' first-turn medians, a
//! hand_*_to_compact one median over every session they list), so a token lever gets the same kpi,
//! improve and effect verdicts as a process one. A canary session is an eval, not work: it leaves
//! the human KPIs and makes the canary ones, scored by the oracle and costed from its outcome row.
//! The rework KPIs are shares of merged PRs (session_outcomes `run::rework`) that a fix rewrote within
//! 7 days (candidate) or within 30 days and named (verified). Each reads the cohort that has had its
//! whole window: sessions that ended the lag before the window, counting only PRs observed that long
//! after their merge. A candidate is a lead, not a defect.

use super::board::{values, values_with};
use super::kpi_why::{self, read, Read, Reads};
use super::tokens;
use super::vals::{add, cnt, kv_text};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Each rework KPI: its lag in days and the flag session-outcomes sets on each PR rework.
const REWORK: [(&str, i64, &str); 2] = [
    ("rework_candidate_7d", 7, "candidate"),
    ("rework_verified_30d", 30, "verified"),
];

/// Which way is better: -1 lower, 1 higher, 0 neither (sessions is volume, not quality).
const BETTER: [(&str, i8); 26] = [
    ("sessions", 0),
    ("merged_prs", 0),
    ("revert_rate", -1),
    ("interrupts_per_day", -1),
    ("cost_per_pr", -1),
    ("ci_red_per_pr", -1),
    ("first_pass_share", 1),
    ("plan_gate_deny_rate", -1),
    ("canary_runs", 0),
    ("canary_pass_rate", 1),
    ("canary_cost_per_task", -1),
    ("canary_min_per_task", -1),
    ("canary_turns_per_task", -1),
    ("responses_per_merged_pr", -1),
    ("context_per_merged_pr", -1),
    ("tool_chars_per_call", -1),
    ("locate_read_share", -1),
    ("reread_share", -1),
    ("cache_write_share", -1),
    ("start_share", -1),
    ("start_context_median", -1),
    ("compactions_per_session", -1),
    ("hand_prompts_to_compact", 1),
    ("hand_responses_to_compact", 0),
    ("rework_candidate_7d", -1),
    ("rework_verified_30d", -1),
];

pub(super) type Obj = Vec<(String, Value)>;

/// jq's `. + {k: v}` on an object: a key it has keeps its place and takes the new value.
pub(super) fn put(o: &mut Obj, k: &str, v: Value) {
    match o.iter_mut().find(|(x, _)| x == k) {
        Some(slot) => slot.1 = v,
        None => o.push((k.to_string(), v)),
    }
}

pub(super) fn string(s: &str) -> Value {
    Value::Str(s.into())
}

/// jq's `d` in the tables: `-` for null, else the value's text.
pub(super) fn dash(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        v => v.text(),
    }
}

/// jq's `split(" ")` on a key list: none for an empty one, an empty key between two spaces.
pub(super) fn split(s: &str) -> impl Iterator<Item = &str> {
    s.split(' ').filter(move |_| !s.is_empty())
}

/// The sum of the value at `path` over the rows, a missing value 0.
pub(super) fn tot(rows: &[&Value], path: &[&str]) -> f64 {
    rows.iter()
        .map(|r| r.dig(path).as_f64().unwrap_or(0.0))
        .fold(0.0, |a, b| a + b)
}

/// `a / b` to 3 places, null over none.
pub(super) fn ratio(a: f64, b: f64) -> Value {
    if b == 0.0 {
        Value::Null
    } else {
        round_to(a / b, 3)
    }
}

/// `x` rounded to `places` decimals, as the jq `* 1000 | round / 1000` idiom does.
pub(super) fn round_to(x: f64, places: i32) -> Value {
    let k = 10f64.powi(places);
    Value::Num((x * k).round() / k)
}

/// The entry's `median`: the middle value in jq's order, as it was written, or the mean of the two
/// middle numbers (null when either is not one, where the jq failed).
pub(super) fn median(mut v: Vec<&Value>) -> Value {
    v.sort_by(|a, b| json::cmp(a, b));
    let len = v.len();
    match (len, len % 2) {
        (0, _) => Value::Null,
        (_, 1) => v[(len - 1) / 2].clone(),
        _ => match (v[len / 2 - 1].as_f64(), v[len / 2].as_f64()) {
            (Some(a), Some(b)) => Value::Num((a + b) / 2.0),
            _ => Value::Null,
        },
    }
}

/// `. > $since and . <= $t` in jq's order of values, so only a number in the window passes.
pub(super) fn in_win(v: &Value, since: i64, t: i64) -> bool {
    json::cmp(v, &Value::Num(since as f64)) == Ordering::Greater
        && json::cmp(v, &Value::Num(t as f64)) != Ordering::Greater
}

/// The `-<yyyy>w<ww>` a canary run slug names, before a `-`, the end or a final newline (jq's `$`;
/// canary_slug).
fn run_week(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    (0..b.len()).find_map(|i| {
        let w = b.get(i + 1..i + 8)?;
        let shape = b[i] == b'-'
            && w[..4].iter().all(u8::is_ascii_digit)
            && w[4] == b'w'
            && w[5..].iter().all(u8::is_ascii_digit);
        let end = match b.get(i + 8) {
            None | Some(b'-') => true,
            Some(b'\n') => i + 9 == b.len(),
            _ => false,
        };
        (shape && end).then(|| &s[i + 1..i + 8])
    })
}

/// The entry's `canary_batch`: the ISO week a score ran in, as its run slug names it, else as its
/// epoch falls.
pub(super) fn canary_batch(r: &Value) -> String {
    match r.at("run").as_str().and_then(run_week) {
        Some(w) => w.to_string(),
        None => clock::local_iso_week(r.at("epoch").as_f64().unwrap_or(0.0) as i64),
    }
}

/// The entry's `canary_base`: claude as dispatch runs it, no pinned effort, the full context.
pub(super) fn canary_base(r: &Value) -> bool {
    let claude = Value::Str("claude".into());
    let none = Value::Str(String::new());
    let full = Value::Str("full".into());
    r.or("harness", &claude) == &claude
        && r.or("effort", &none) == &none
        && r.or("context", &full) == &full
}

/// A canary score row and its pass once graded (the entry's `canary_graded`): null for an
/// instrument fault, a runner not found (rc 127), an oracle that could not run (rc 98), and every
/// run of a batch whose positive control failed on its latest run of a task.
pub(super) struct Canary {
    pub(super) row: Value,
    pub(super) pass: Value,
    /// jq's `instrument: true`: the fault that made it not run
    pub(super) fault: bool,
}

pub(super) fn graded(k: Vec<Value>) -> Vec<Canary> {
    let batch: Vec<String> = k.iter().map(canary_batch).collect();
    // max_by keeps the last of the newest
    let mut latest: HashMap<(String, String), usize> = HashMap::new();
    for (i, r) in k.iter().enumerate() {
        if r.at("control") != &Value::Bool(true) || r.at("pass") == &Value::Null {
            continue;
        }
        let g = (batch[i].clone(), r.at("id").to_json());
        let newer = latest
            .get(&g)
            .is_none_or(|&j| json::cmp(r.at("epoch"), k[j].at("epoch")) != Ordering::Less);
        if newer {
            latest.insert(g, i);
        }
    }
    let bad: HashSet<&str> = latest
        .values()
        .filter(|&&j| k[j].at("pass") == &Value::Bool(false))
        .map(|&j| batch[j].as_str())
        .collect();
    let fault: Vec<bool> = k
        .iter()
        .zip(&batch)
        .map(|(r, b)| {
            let rc = r.at("rc");
            rc == &Value::Num(127.0) || rc == &Value::Num(98.0) || bad.contains(b.as_str())
        })
        .collect();
    k.into_iter()
        .zip(fault)
        .map(|(row, f)| Canary {
            pass: if f {
                Value::Null
            } else {
                row.at("pass").clone()
            },
            row,
            fault: f,
        })
        .collect()
}

/// canary verdict's word for `run` (canary_cmd's verdict): its newest graded score as
/// instrument, not-run, pass or fail, with that score; none when it has no score.
pub(super) fn canary_verdict(k: Vec<Value>, run: &str) -> Option<(&'static str, Canary)> {
    let run = Value::Str(run.into());
    // max_by keeps the last of the newest, as jq's does
    let newest = graded(k)
        .into_iter()
        .filter(|g| g.row.at("run") == &run)
        .max_by(|a, b| json::cmp(a.row.at("epoch"), b.row.at("epoch")))?;
    let word = if newest.fault || newest.row.at("instrument").truthy() {
        "instrument"
    } else if newest.pass == Value::Null {
        "not-run"
    } else if newest.pass.truthy() {
        "pass"
    } else {
        "fail"
    };
    Some((word, newest))
}

/// The rows a window reads, each as jq's `--slurpfile` read its file: `$o` the newest outcome row
/// of each session, `$c` the claimed CI rows, `$k` the canary scores; `tk` is the token snapshots, read from their dir.
pub struct Rows {
    o: Vec<Value>,
    c: Vec<Value>,
    k: Vec<Canary>,
    tk: Vec<Value>,
    /// the entry's `bots`: runner and canary sessions
    bots: HashSet<String>,
    /// `$o | INDEX(.session_id)`
    by_session: HashMap<String, usize>,
}

/// What of a value a reader keeps: all of it, the named keys of an object (each cut to its own
/// keep), or each item of an array cut to one keep. Anything else keeps the value whole, so `at`
/// and `items` read the slim row as they read the full one.
enum Keep {
    All,
    Keys(&'static [(&'static str, Keep)]),
    Each(&'static Keep),
}

/// The fields of an outcome row the KPIs read (`humans`, `outcome` and what reads them), kept as
/// each row is read: held whole, the newest row of every session is most of the kpi ops' memory. A
/// KPI that reads a new outcome field adds it here.
const OUTCOME: Keep = Keep::Keys(&[
    ("session_id", Keep::All),
    ("runner", Keep::All),
    ("project", Keep::All),
    ("updated_epoch", Keep::All),
    ("prs_merged", Keep::All),
    ("reverted_7d", Keep::All),
    ("cost_usd", Keep::All),
    ("duration_s", Keep::All),
    ("corrections", Keep::Keys(&[("interrupts", Keep::All)])),
    (
        "plan_gate",
        Keep::Keys(&[("denied", Keep::All), ("exits", Keep::All)]),
    ),
    ("activity", Keep::Keys(&[("api_messages", Keep::All)])),
    (
        "prs",
        Keep::Each(&Keep::Keys(&[(
            "rework",
            Keep::Keys(&[
                ("seen_days", Keep::All),
                ("candidate", Keep::All),
                ("verified", Keep::All),
            ]),
        )])),
    ),
]);

/// `v` cut to `k`, into a buffer of its own: a `collect` would reuse the row's, sized for every
/// field it had.
fn slim(v: Value, k: &Keep) -> Value {
    match (k, v) {
        (Keep::Keys(ks), Value::Obj(kv)) => {
            let mut kept = Obj::with_capacity(ks.len());
            for (n, v) in kv {
                if let Some((_, sub)) = ks.iter().find(|(x, _)| *x == n) {
                    kept.push((n, slim(v, sub)));
                }
            }
            Value::Obj(kept)
        }
        (Keep::Each(sub), Value::Arr(a)) => {
            Value::Arr(a.into_iter().map(|v| slim(v, sub)).collect())
        }
        (_, v) => v,
    }
}

impl Rows {
    pub fn load(o: &Path, c: &Path, k: &Path, tk: &Path) -> Result<Rows, String> {
        let o = values_with(o, |v| slim(v, &OUTCOME))?;
        Ok(Rows::of_slim(
            o,
            values(c)?,
            values(k)?,
            tokens::kpi_rows(tk),
        ))
    }

    /// The tests' rows, slimmed as `load` slims them, so a KPI that reads a field `OUTCOME` drops
    /// fails its own test.
    #[cfg(test)]
    pub fn new(o: Vec<Value>, c: Vec<Value>, k: Vec<Value>, tk: Vec<Value>) -> Rows {
        Rows::of_slim(o.into_iter().map(|v| slim(v, &OUTCOME)).collect(), c, k, tk)
    }

    fn of_slim(o: Vec<Value>, c: Vec<Value>, k: Vec<Value>, tk: Vec<Value>) -> Rows {
        let runner = |r: &&Value| {
            r.at("runner") == &Value::Bool(true) || r.at("project").as_str() == Some("_runner")
        };
        let bots = o
            .iter()
            .filter(runner)
            .map(|r| r.at("session_id"))
            .chain(k.iter().map(|r| r.at("session_id")).filter(|s| s.truthy()))
            .map(Value::text)
            .collect();
        let by_session = o
            .iter()
            .enumerate()
            .map(|(i, r)| (r.at("session_id").text(), i))
            .collect();
        Rows {
            o,
            c,
            k: graded(k),
            tk,
            bots,
            by_session,
        }
    }

    fn bot(&self, r: &Value) -> bool {
        r.at("session_id")
            .as_str()
            .is_some_and(|s| self.bots.contains(s))
    }

    /// The entry's `humans`: the human sessions that ended in ($since, $t].
    fn humans(&self, since: i64, t: i64) -> Vec<&Value> {
        self.o
            .iter()
            .filter(|r| !self.bot(r) && in_win(r.at("updated_epoch"), since, t))
            .collect()
    }

    /// The outcome row of a canary score's session (`$os[.session_id // ""]`).
    fn outcome(&self, r: &Value) -> Option<&Value> {
        let sid = match r.at("session_id") {
            Value::Str(s) => s.as_str(),
            Value::Null | Value::Bool(false) => "",
            _ => return None,
        };
        self.by_session.get(sid).map(|&i| &self.o[i])
    }

    /// The entry's `reworked`: of the PRs the cohort ending lag days before $t merged and observed
    /// a whole lag after, the share whose rework sets the flag.
    fn reworked(&self, t: i64, d: i64, lag: i64, flag: &str) -> Read {
        let u = t - lag * 86400;
        let lag_v = Value::Num(lag as f64);
        let r: Vec<&Value> = self
            .humans(u - d * 86400, u)
            .into_iter()
            .flat_map(|o| o.at("prs").items())
            .map(|p| p.at("rework"))
            .filter(|w| w.truthy() && json::cmp(w.at("seen_days"), &lag_v) != Ordering::Less)
            .collect();
        let hit = r.iter().filter(|w| w.at(flag).truthy()).count();
        read(
            ratio(hit as f64, r.len() as f64),
            "no merged PR has been watched for the whole rework window",
        )
    }

    /// The entry's `win($t; $d)`, in its key order.
    pub fn win(&self, t: i64, d: i64) -> Obj {
        kpi_why::values(self.reads(t, d))
    }

    /// `win`, each null as its reason: the denominator that was zero.
    fn reads(&self, t: i64, d: i64) -> Reads {
        let since = t - d * 86400;
        let mut out = self.work_kpis(since, t, d);
        out.extend(self.canary_kpis(since, t));
        out.extend(self.token_kpis(since, t));
        for (k, lag, flag) in REWORK {
            out.push((k.into(), self.reworked(t, d, lag, flag)));
        }
        out
    }

    fn work_kpis(&self, since: i64, t: i64, d: i64) -> Reads {
        let s = self.humans(since, t);
        let merged = |r: &&Value| in_win(r.at("merged_epoch"), since, t);
        let ci: Vec<&Value> = self
            .c
            .iter()
            .filter(merged)
            .filter(|r| !self.bot(r))
            .collect();
        let prs_seen: HashSet<String> = (self.c.iter().filter(merged))
            .map(|r| format!("{}#{}", r.at("repo").to_json(), r.at("number").to_json()))
            .collect();
        let prs = tot(&s, &["prs_merged"]);
        let zero = Value::Num(0.0);
        let ran: Vec<&&Value> = ci
            .iter()
            .filter(|r| json::cmp(r.or("gate_runs", &zero), &zero) == Ordering::Greater)
            .collect();
        let first = ran.iter().filter(|r| r.at("gate_red") == &zero).count();
        let gate = |k: &str| tot(&s, &["plan_gate", k]);
        let per_pr = |k: &str| read(ratio(tot(&s, &[k]), prs), "no human session merged a PR");
        vec![
            ("sessions".into(), Ok(cnt(s.len()))),
            ("merged_prs".into(), Ok(cnt(prs_seen.len()))),
            ("revert_rate".into(), per_pr("reverted_7d")),
            (
                "interrupts_per_day".into(),
                Ok(ratio(tot(&s, &["corrections", "interrupts"]), d as f64)),
            ),
            ("cost_per_pr".into(), per_pr("cost_usd")),
            (
                "ci_red_per_pr".into(),
                read(
                    ratio(tot(&ci, &["ci_red"]), ci.len() as f64),
                    "no merged PR has a CI row",
                ),
            ),
            (
                "first_pass_share".into(),
                read(
                    ratio(first as f64, ran.len() as f64),
                    "no merged PR has a gate run",
                ),
            ),
            (
                "plan_gate_deny_rate".into(),
                read(
                    ratio(gate("denied"), gate("exits")),
                    "no plan was put to the plan gate",
                ),
            ),
        ]
    }

    fn canary_kpis(&self, since: i64, t: i64) -> Reads {
        let kw: Vec<&Canary> = (self.k.iter())
            .filter(|r| canary_base(&r.row) && r.pass != Value::Null)
            .filter(|r| in_win(r.row.at("epoch"), since, t))
            .collect();
        let ks: Vec<&Value> = kw.iter().filter_map(|r| self.outcome(&r.row)).collect();
        let passed = kw.iter().filter(|r| r.pass == Value::Bool(true)).count();
        let turns: Vec<f64> = (ks.iter())
            .filter_map(|r| r.dig(&["activity", "api_messages"]).as_f64())
            .collect();
        let per_task = |a: f64| {
            read(
                ratio(a, ks.len() as f64),
                "no baseline canary run has an outcome row",
            )
        };
        vec![
            ("canary_runs".into(), Ok(cnt(kw.len()))),
            (
                "canary_pass_rate".into(),
                read(
                    ratio(passed as f64, kw.len() as f64),
                    "no scored baseline canary run",
                ),
            ),
            (
                "canary_cost_per_task".into(),
                per_task(tot(&ks, &["cost_usd"])),
            ),
            (
                "canary_min_per_task".into(),
                per_task(tot(&ks, &["duration_s"]) / 60.0),
            ),
            (
                "canary_turns_per_task".into(),
                read(
                    ratio(turns.iter().fold(0.0, |a, b| a + b), turns.len() as f64),
                    "no baseline canary run has a message count",
                ),
            ),
        ]
    }

    /// The token snapshots dated inside [since, t), by local day, and the undated row of a folder
    /// that did not list, which is in every window.
    fn token_days(&self, since: i64, t: i64) -> Vec<&Value> {
        let (d0, d1) = (clock::local_day(since), clock::local_day(t));
        (self.tk.iter())
            .filter(|r| match r.at("date").as_str() {
                Some(x) => *x >= *d0 && *x < *d1,
                None => r.at("unread").truthy(),
            })
            .collect()
    }

    fn token_kpis(&self, since: i64, t: i64) -> Reads {
        let days = self.token_days(since, t);
        let (lost, tw): (Vec<&Value>, Vec<&Value>) =
            days.into_iter().partition(|r| r.at("unread").truthy());
        let cut = match lost.len() {
            0 => String::new(),
            _ if lost.iter().any(|r| r.at("date").as_str().is_none()) => {
                "unread: the token-usage folder; ".into()
            }
            n => format!("unread: {n} token-usage snapshot(s); "),
        };
        let rows = token_ratios(&tw).into_iter().chain(token_sessions(&tw));
        rows.map(|(k, v)| {
            let none = |why| match tw.is_empty() {
                true => format!("{cut}no token-usage snapshot"),
                false => format!("{cut}{why}"),
            };
            (k, v.map_err(none))
        })
        .collect()
    }
}

fn per(rows: &[&Value], a: &[&str], b: &[&str]) -> Value {
    ratio(tot(rows, a), tot(rows, b))
}

/// The token KPIs that divide one total of the snapshots by another; a per-PR one, and the start
/// share, only over the snapshots that carry the field.
fn token_ratios(tw: &[&Value]) -> Reads {
    let numeric = |p: &[&str]| -> Vec<&Value> {
        let has = |r: &&Value| r.dig(p).as_f64().is_some();
        tw.iter().copied().filter(has).collect()
    };
    let (tp, ts) = (
        numeric(&["merged_prs"]),
        numeric(&["context_split", "start"]),
    );
    let per_pr = |k: &str| per(&tp, &["totals", k], &["merged_prs"]);
    let ctx = per_pr("context");
    let ctx = ctx.as_f64().map_or(ctx, |x| Value::Num(x.round()));
    let total = |a: &str, b: &str| per(tw, &["totals", a], &["totals", b]);
    let reads = |k: &str| per(tw, &["reads", k], &["reads", "reads"]);
    let start = per(&ts, &["context_split", "start"], &["totals", "context"]);
    let no_pr = "no token-usage snapshot counts a merged PR";
    let no_call = "the token-usage snapshots count no tool call";
    let no_read = "the token-usage snapshots count no file read";
    let no_context = "the token-usage snapshots count no context";
    let rows = [
        ("responses_per_merged_pr", per_pr("responses"), no_pr),
        ("context_per_merged_pr", ctx, no_pr),
        (
            "tool_chars_per_call",
            total("tool_chars", "tool_calls"),
            no_call,
        ),
        ("locate_read_share", reads("locate_then_read"), no_read),
        ("reread_share", reads("reread_same_lines"), no_read),
        (
            "cache_write_share",
            total("cache_write", "context"),
            no_context,
        ),
        ("start_share", start, no_context),
    ];
    rows.map(|(k, v, none)| (k.into(), read(v, none))).into()
}

/// The token KPIs over the sessions the snapshots list.
fn token_sessions(tw: &[&Value]) -> Reads {
    let hand = |k: &str| {
        let each = tw
            .iter()
            .flat_map(|r| r.dig(&["hand_to_compact", k]).items());
        median(each.collect())
    };
    let start_med = (tw.iter().map(|r| r.at("start_context_median")))
        .filter(|v| v.as_f64().is_some())
        .collect();
    let compactions = per(tw, &["compactions"], &["sessions"]);
    let no_start = "no token-usage snapshot has a first-turn median";
    let no_session = "the token-usage snapshots count no session";
    let no_hand = "the token-usage snapshots list no hand-driven session that compacted";
    let rows = [
        ("start_context_median", median(start_med), no_start),
        ("compactions_per_session", compactions, no_session),
        ("hand_prompts_to_compact", hand("prompts"), no_hand),
        ("hand_responses_to_compact", hand("responses"), no_hand),
    ];
    rows.map(|(k, v, none)| (k.into(), read(v, none))).into()
}

/// What kpi_json grades the windows with: the live KPI object (kpi_live), the thresholds (as kv_json
/// printed them), the ledger's `key=value` counts, and the entry's key lists that order them.
pub struct Grade {
    pub live: Value,
    pub limits: Value,
    pub counts: String,
    /// KPI_LIVE: a `<reader>: <key> <key>` line for each source
    pub live_keys: String,
    /// fact-owners' two
    pub owner_keys: String,
    /// KPI_NOW
    pub counted_keys: String,
    /// `kpi --at`: the live and counted KPIs are read now, never for a past time
    pub past: bool,
}

/// `(x | numbers) // null`.
fn number(v: &Value) -> Value {
    match v.as_f64() {
        Some(_) => v.clone(),
        None => Value::Null,
    }
}

/// The sorted keys of an object (jq's `keys`).
fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = match v {
        Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
        _ => Vec::new(),
    };
    k.sort_unstable();
    k.dedup();
    k
}

fn row(d7: Value, d28: Value, now: bool) -> Obj {
    vec![
        ("7d".into(), d7),
        ("28d".into(), d28),
        ("now".into(), Value::Bool(now)),
    ]
}

/// The bars that are not an operator's choice, each a count that only shrinks. A PR that brings one
/// down lowers it here; kpi-thresholds holds the bars the human tunes.
const FIXED_MAX: [(&str, f64); 3] = [
    ("dup_pairs", 0.0),
    ("worktrees_held", 40.0),
    ("worktrees_held_over_7d", 20.0),
];

/// fn_over_cap's bar burns down: the base, the step each whole week takes off it, and the day it
/// starts (days since 1970, 2026-12-08). A week with no split trips it (ar-7210).
const FN_OVER_CAP: (i64, i64, i64) = (504, 20, 20795);

/// `k`'s constant bar at `t`, None for a KPI that has none.
fn fixed_max(k: &str, t: i64) -> Option<Value> {
    if k == "fn_over_cap" {
        let (base, step, from) = FN_OVER_CAP;
        let weeks = (t.div_euclid(86400) - from) / 7;
        return Some(Value::Num((base - weeks.max(0) * step).max(0) as f64));
    }
    let (_, n) = FIXED_MAX.iter().find(|(name, _)| *name == k)?;
    Some(Value::Num(*n))
}

impl Grade {
    /// The live keys in table order: the named lists, then every runner_score_ KPI the live object
    /// or a threshold names; each after its reader.
    fn live_list(&self) -> Vec<(&str, &str)> {
        let mut runner: Vec<&str> = (keys(&self.live).into_iter())
            .chain(keys(&self.limits))
            .filter(|k| k.starts_with("runner_score_"))
            .map(|k| (k.strip_suffix("_min").or(k.strip_suffix("_max"))).unwrap_or(k))
            .collect();
        runner.sort_unstable();
        runner.dedup();
        (self.live_keys.lines())
            .map(|l| l.split_once(": ").unwrap_or(("its source", l)))
            .flat_map(|(reader, ks)| split(ks).map(move |k| (reader, k)))
            .chain(runner.into_iter().map(|k| ("judge-eval kpi", k)))
            .collect()
    }

    /// `row` with why each null window is: `why`'s reason, or that `--at` has no past value.
    fn explained(&self, row: Obj, why: impl Fn(&str) -> String) -> Obj {
        kpi_why::explain(row, |w| match self.past {
            true => "not kept for a past time (--at)".into(),
            false => why(w),
        })
    }

    fn live_row(&self, reader: &str, k: &str) -> Obj {
        let empty = Value::Obj(Vec::new());
        let c = self.live.or(k, &empty);
        let v = row(number(c.at("7d")), number(c.at("28d")), false);
        let mut v = self.explained(v, |w| kpi_why::live(reader, c, w));
        for x in ["n", "unserved"] {
            if c.at(x) != &Value::Null {
                v.push((x.into(), c.at(x).clone()));
            }
        }
        v
    }

    fn counted_row(&self, k: &str) -> Obj {
        let n =
            |k: &str| (kv_text(&self.counts, k).and_then(json::tonumber)).unwrap_or(Value::Null);
        let v = row(n(k), Value::Null, true);
        let why = |w: &str| kpi_why::counted(k, kv_text(&self.counts, k), w);
        let mut v = self.explained(v, why);
        let short = n(&format!("{k}_short_days"));
        if short != Value::Null {
            v.push(("short_days".into(), short));
        }
        v
    }

    /// owner_debt and unowned: counted now by fact-owners, which kpi_live reads.
    fn owner_row(&self, k: &str) -> Obj {
        let v = row(number(self.live.at(k)), Value::Null, true);
        self.explained(v, kpi_why::owned)
    }

    /// Its threshold, bound and status: past when the 7d value is beyond the bound.
    fn graded(&self, k: &str, mut v: Obj, t: i64) -> Value {
        let max = fixed_max(k, t).unwrap_or_else(|| number(self.limits.at(&format!("{k}_max"))));
        let min = number(self.limits.at(&format!("{k}_min")));
        let (threshold, bound) = match (&max, &min) {
            (Value::Null, Value::Null) => (Value::Null, Value::Null),
            (Value::Null, m) => (m.clone(), Value::Str("min".into())),
            (m, _) => (m.clone(), Value::Str("max".into())),
        };
        let d7 = Value::Obj(v.clone()).at("7d").clone();
        let past = match bound.as_str() {
            Some("max") => json::cmp(&d7, &threshold) == Ordering::Greater,
            Some(_) => json::cmp(&d7, &threshold) == Ordering::Less,
            None => false,
        };
        let status = if threshold == Value::Null || d7 == Value::Null {
            "-"
        } else if past {
            "past"
        } else {
            "ok"
        };
        put(&mut v, "threshold", threshold);
        put(&mut v, "bound", bound);
        put(&mut v, "status", Value::Str(status.into()));
        Value::Obj(v)
    }
}

/// The rows of the counted-now `keys` alone, graded as kpi_json grades them, from the count's
/// `key=value` lines.
pub fn counted(keys: &str, counts: &str, limits: Value, t: i64) -> Value {
    let g = Grade {
        live: Value::Obj(Vec::new()),
        limits,
        counts: counts.to_string(),
        live_keys: String::new(),
        owner_keys: String::new(),
        counted_keys: String::new(),
        past: false,
    };
    let mut out = Obj::new();
    for k in split(keys) {
        put(&mut out, k, g.graded(k, g.counted_row(k), t));
    }
    Value::Obj(out)
}

/// kpi_json: one object keyed by KPI, in table order, each row graded against its threshold and one
/// with a null window saying why (kpi_why.rs).
pub fn report(rows: &Rows, t: i64, g: &Grade) -> Value {
    let (w7, w28) = (rows.reads(t, 7), rows.reads(t, 28));
    let mut e: Vec<(String, Obj)> = w7
        .into_iter()
        .zip(w28)
        .map(|((k, a), (_, b))| {
            let c = Value::Obj(kpi_why::windows_of(a, b));
            let v = row(c.at("7d").clone(), c.at("28d").clone(), false);
            (k, kpi_why::explain(v, |w| c.dig(&["why", w]).text()))
        })
        .collect();
    let live = g.live_list().into_iter();
    e.extend(live.map(|(reader, k)| (k.to_string(), g.live_row(reader, k))));
    e.extend(split(&g.owner_keys).map(|k| (k.to_string(), g.owner_row(k))));
    e.extend(split(&g.counted_keys).map(|k| (k.to_string(), g.counted_row(k))));
    // from_entries: a repeated key keeps its first place and its last value
    let mut out = Obj::new();
    for (k, v) in e {
        let v = g.graded(&k, v, t);
        put(&mut out, &k, v);
    }
    Value::Obj(out)
}

/// `// "-"` in a table cell.
fn cell(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        "-".into()
    }
}

/// kpi_table: the markdown table kpi prints and the scorecard carries, then why each `-` reads so.
pub fn table(kpis: &Value, days: i64) -> String {
    let mut out = String::from("| KPI | 7d | 28d | threshold | status |\n|---|---|---|---|---|\n");
    let Value::Obj(kv) = kpis else { return out };
    for (k, v) in kv {
        let now = if v.at("now").truthy() { " (now)" } else { "" };
        let d7 = v.at("7d");
        let short = match v.at("short_days") {
            Value::Null => String::new(),
            _ if d7 == &Value::Null => String::new(),
            s => format!(" ({}d of {days})", s.text()),
        };
        let bound = if v.at("bound").truthy() {
            format!("{} {}", v.at("bound").text(), v.at("threshold").text())
        } else {
            "-".into()
        };
        out.push_str(&format!(
            "| {k}{now} | {}{short} | {} | {bound} | {} |\n",
            cell(d7),
            cell(v.at("28d")),
            v.at("status").text()
        ));
    }
    out + &kpi_why::list(kpis)
}

/// kpi --trend: one row a day, oldest first, each its date, the 7d windows as of that day's end
/// and then `tail` of that end (the churn KPIs).
pub fn trend(rows: &Rows, t: i64, days: i64, tail: impl Fn(i64) -> Obj) -> Vec<Value> {
    (0..days)
        .rev()
        .map(|i| {
            let at = t - i * 86400;
            let mut o: Obj = vec![("date".into(), Value::Str(clock::local_day(at)))];
            for (k, v) in rows.win(at, 7).into_iter().chain(tail(at)) {
                put(&mut o, &k, v);
            }
            Value::Obj(o)
        })
        .collect()
}

/// An effect split: the change at `at`, `days` either side, the control split at `compare`; a side
/// is pending until `now` is past its window; a move inside `flat` (relative) is flat.
pub struct Effect {
    pub reference: String,
    pub at: i64,
    pub compare: i64,
    pub days: i64,
    pub now: i64,
    pub flat: f64,
}

/// The entry's `move`: improved or regressed when the value moved more than `flat` the way `dir`
/// says, flat inside that, - with no value.
fn moved(b: &Value, a: &Value, dir: i8, flat: f64) -> &'static str {
    let (Some(b), Some(a)) = (b.as_f64(), a.as_f64()) else {
        return "-";
    };
    if dir == 0 {
        return "-";
    }
    let rel = if b == 0.0 {
        match a {
            0.0 => 0.0,
            a if a > 0.0 => 1.0,
            _ => -1.0,
        }
    } else {
        (a - b) / b.abs()
    };
    if rel.abs() <= flat {
        "flat"
    } else if rel * f64::from(dir) > 0.0 {
        "improved"
    } else {
        "regressed"
    }
}

/// One change point: its time and the windows either side of it.
struct Point {
    x: i64,
    before: Obj,
    after: Obj,
}

impl Effect {
    fn point(&self, rows: &Rows, x: i64) -> Point {
        Point {
            x,
            before: rows.win(x, self.days),
            after: rows.win(x + self.days * 86400, self.days),
        }
    }

    /// {before, after, verdict} of one KPI at one point; a rework KPI reads its cohort lag days
    /// later, so it is pending that much longer.
    fn split(&self, rows: &Rows, p: &Point, k: &str, dir: i8) -> (Value, Value, &'static str) {
        let d = self.days;
        let rework = REWORK.iter().find(|r| r.0 == k);
        let lag = rework.map_or(0, |r| r.1);
        let done = self.now >= p.x + (d + lag) * 86400;
        let side =
            |o: &Obj| (o.iter().find(|(x, _)| x == k)).map_or(Value::Null, |(_, v)| v.clone());
        let cohort = |t, lag, flag| rows.reworked(t, d, lag, flag).unwrap_or(Value::Null);
        let (b, a) = match rework {
            Some(&(_, lag, flag)) => (
                cohort(p.x + lag * 86400, lag, flag),
                cohort(p.x + (d + lag) * 86400, lag, flag),
            ),
            None => (side(&p.before), side(&p.after)),
        };
        let verdict = if done {
            moved(&b, &a, dir, self.flat)
        } else {
            "pending"
        };
        (b, if done { a } else { Value::Null }, verdict)
    }

    /// effect's JSON: each windowed KPI before and after, its verdict, the control's and the net.
    pub fn report(&self, rows: &Rows) -> Value {
        let (pt, pc) = (self.point(rows, self.at), self.point(rows, self.compare));
        let kpis = pt
            .before
            .iter()
            .map(|(k, _)| {
                let dir = BETTER.iter().find(|b| b.0 == k).map_or(0, |b| b.1);
                let (before, after, verdict) = self.split(rows, &pt, k, dir);
                let ctl = self.split(rows, &pc, k, dir).2;
                let net = if matches!(verdict, "improved" | "regressed") && verdict == ctl {
                    "as control"
                } else {
                    verdict
                };
                let s = |x: &str| Value::Str(x.into());
                Value::Obj(vec![
                    ("kpi".into(), s(k)),
                    ("before".into(), before),
                    ("after".into(), after),
                    ("verdict".into(), s(verdict)),
                    ("control".into(), s(ctl)),
                    ("net".into(), s(net)),
                ])
            })
            .collect();
        Value::Obj(vec![
            ("ref".into(), Value::Str(self.reference.clone())),
            ("at".into(), Value::Str(clock::utc_z(self.at))),
            ("days".into(), Value::Num(self.days as f64)),
            ("compare".into(), Value::Str(clock::utc_z(self.compare))),
            ("kpis".into(), Value::Arr(kpis)),
        ])
    }
}

/// effect's text: the heading line and one table row a KPI.
pub fn effect_text(e: &Value) -> String {
    let mut out = format!(
        "effect of {} at {}, {}d before vs after; control: the same split at {}:\n",
        e.at("ref").text(),
        e.at("at").text(),
        e.at("days").text(),
        e.at("compare").text()
    );
    out.push_str("| KPI | before | after | verdict | control | net |\n|---|---|---|---|---|---|\n");
    for k in e.at("kpis").items() {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            k.at("kpi").text(),
            cell(k.at("before")),
            cell(k.at("after")),
            k.at("verdict").text(),
            k.at("control").text(),
            k.at("net").text()
        ));
    }
    out
}

/// A matrix cell's mark: its status letter, and its passes of runs when it ran.
fn mark(c: &Value) -> String {
    let letter = match c.at("status").as_str() {
        Some("proven") => "P",
        Some("failing") => "F",
        Some("excluded") => "X",
        Some("no work") => "-",
        Some("empty") => ".",
        _ => "",
    };
    let runs = add([c.at("pass"), c.at("fail")]);
    match json::cmp(&runs, &Value::Num(0.0)) {
        Ordering::Greater => format!("{letter} {}/{}", c.at("pass").text(), runs.text()),
        _ => letter.to_string(),
    }
}

/// canary matrix's text: the matrix as a grid (P proven, F failing, X excluded, - no work, . empty)
/// with the modes and the exclusions beneath.
pub fn matrix_text(m: &Value) -> String {
    let mut out = vec![format!(
        "{} since {}: P proven, F failing, X excluded, - no work, . empty; n/m is passes of runs",
        m.at("harness").text(),
        m.at("since").text()
    )];
    let stacks = m.at("stacks").items().iter().map(Value::text);
    out.push(
        std::iter::once("kind".to_string())
            .chain(stacks)
            .collect::<Vec<_>>()
            .join("\t"),
    );
    let cells = m.at("cells").items();
    for k in m.at("kinds").items() {
        let marks = cells.iter().filter(|c| c.at("kind") == k).map(mark);
        out.push(
            std::iter::once(k.text())
                .chain(marks)
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    out.push(String::new());
    let modes = m.at("modes").items();
    for d in modes {
        let tail = |key: &str| match d.at(key) {
            v if v.truthy() => format!("\t{}", v.text()),
            _ => String::new(),
        };
        out.push(format!(
            "mode {}\t{}\t{} pass {} fail{}{}",
            d.at("mode").text(),
            d.at("status").text(),
            d.at("pass").text(),
            d.at("fail").text(),
            tail("evidence"),
            tail("why")
        ));
    }
    for x in m.at("excluded").items() {
        let name = x.or("kind", x.or("mode", x.at("stack")));
        out.push(format!("excluded {}\t{}", name.text(), x.at("why").text()));
    }
    out.push(format!("empty: {}", empties(m)));
    out.iter().map(|l| l.clone() + "\n").collect()
}

/// The matrix's empty cells and modes.
fn empties(m: &Value) -> usize {
    let empty = Value::Str("empty".into());
    let (cells, modes) = (m.at("cells").items(), m.at("modes").items());
    cells
        .iter()
        .chain(modes)
        .filter(|v| v.at("status") == &empty)
        .count()
}

/// The scorecard's canary matrix section table: the matrix as the scorecard's markdown, kinds by
/// stack, then the modes, the exclusions and the empty count.
pub fn matrix_md(m: &Value) -> String {
    let row = |cols: Vec<String>| format!("| {} |", cols.join(" | "));
    let stacks: Vec<String> = m.at("stacks").items().iter().map(|v| v.text()).collect();
    let mut out = vec![
        row(std::iter::once("Kind".into())
            .chain(stacks.clone())
            .collect()),
        format!("|---{}|", "|---".repeat(stacks.len())),
    ];
    let cells = m.at("cells").items();
    for k in m.at("kinds").items() {
        let marks = cells.iter().filter(|c| c.at("kind") == k).map(mark);
        out.push(row(std::iter::once(k.text()).chain(marks).collect()));
    }
    out.extend(
        [
            "",
            "| Mode | Status | Pass | Fail | Newest |",
            "|---|---|---|---|---|",
        ]
        .map(String::from),
    );
    let dash = Value::Str("-".into());
    for d in m.at("modes").items() {
        let newest = d.or("evidence", d.or("why", &dash));
        let cols = ["mode", "status", "pass", "fail"].map(|k| d.at(k).text());
        out.push(row(cols.into_iter().chain([newest.text()]).collect()));
    }
    let excluded: Vec<String> = m
        .at("excluded")
        .items()
        .iter()
        .map(|x| {
            format!(
                "{} ({})",
                x.or("kind", x.or("mode", x.at("stack"))).text(),
                x.at("why").text()
            )
        })
        .collect();
    out.push(String::new());
    out.push(format!(
        "Excluded: {}. Empty cells: {}.",
        excluded.join("; "),
        empties(m)
    ));
    out.iter().map(|l| l.clone() + "\n").collect()
}

/// kpi.sh's kpi_past: `<kpi> <7d> (<bound> <threshold>)` for each KPI past its threshold.
pub fn past(kpis: &Value) -> Result<String, String> {
    let Value::Obj(kv) = kpis else {
        return Err(format!("kpi-past: no KPI object: {}", kpis.to_json()));
    };
    let past = Value::Str("past".into());
    Ok(kv
        .iter()
        .filter(|(_, v)| v.at("status") == &past)
        .map(|(k, v)| {
            format!(
                "{k} {} ({} {})\n",
                v.at("7d").text(),
                v.at("bound").text(),
                v.at("threshold").text()
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).expect(s)
    }

    fn vs(s: &[&str]) -> Vec<Value> {
        s.iter().map(|x| v(x)).collect()
    }

    fn key<'a>(o: &'a Obj, k: &str) -> &'a Value {
        &o.iter().find(|(x, _)| x == k).expect(k).1
    }

    const T: i64 = 1_765_000_000;

    #[test]
    fn the_canary_baseline_is_claude_at_no_pinned_effort_on_the_full_context() {
        for row in [
            r#"{}"#,
            r#"{"harness":"claude","effort":"","context":"full"}"#,
            r#"{"context":null}"#,
        ] {
            assert!(canary_base(&v(row)), "{row} is the baseline");
        }
        for row in [
            r#"{"harness":"codex"}"#,
            r#"{"effort":"high"}"#,
            r#"{"context":"domain"}"#,
            r#"{"context":"minimal"}"#,
        ] {
            assert!(!canary_base(&v(row)), "{row} is a lane of its own");
        }
    }

    #[test]
    fn a_key_list_splits_as_jq_splits_it() {
        fn got(s: &str) -> Vec<&str> {
            split(s).collect()
        }
        assert!(got("").is_empty(), "an empty list has no key");
        assert_eq!(got("a b"), ["a", "b"]);
        assert_eq!(got("a  b"), ["a", "", "b"]);
    }

    #[test]
    fn a_run_week_ends_the_slug_or_comes_before_a_dash_or_a_final_newline() {
        assert_eq!(run_week("canary-2025w01"), Some("2025w01"));
        assert_eq!(run_week("canary-2025w01-b"), Some("2025w01"));
        assert_eq!(run_week("canary-2025w01\n"), Some("2025w01"));
        assert_eq!(run_week("canary-2025w01\nb"), None);
        assert_eq!(run_week("canary-2025w012"), None);
        assert_eq!(run_week("x-25w01-2025w02"), Some("2025w02"));
    }

    #[test]
    fn a_failed_control_voids_its_batch_until_a_rerun_passes() {
        let k = vs(&[
            r#"{"run":"r-2025w01","id":"a","control":true,"pass":false,"epoch":1}"#,
            r#"{"run":"r-2025w01","id":"b","pass":true,"epoch":2}"#,
            r#"{"run":"r-2025w02","id":"a","control":true,"pass":false,"epoch":3}"#,
            r#"{"run":"r-2025w02","id":"a","control":true,"pass":true,"epoch":4}"#,
            r#"{"run":"r-2025w02","id":"c","pass":true,"rc":127,"epoch":5}"#,
            r#"{"run":"r-2025w02","id":"d","pass":false,"epoch":6}"#,
        ]);
        let p: Vec<Value> = graded(k).into_iter().map(|c| c.pass).collect();
        assert_eq!(
            p,
            vs(&["null", "null", "false", "true", "null", "false"]),
            "w01 is void; w02's rerun passed; rc 127 is a fault"
        );
    }

    #[test]
    fn a_window_reads_human_sessions_and_leaves_runners_and_canaries_out() {
        let o = vs(&[
            r#"{"session_id":"h1","updated_epoch":1764999000,"prs_merged":2,"cost_usd":3,"reverted_7d":1}"#,
            r#"{"session_id":"h2","updated_epoch":1764990000,"prs_merged":0,"cost_usd":1}"#,
            r#"{"session_id":"r1","runner":true,"updated_epoch":1764999000,"prs_merged":5,"cost_usd":9}"#,
            r#"{"session_id":"k1","updated_epoch":1764999000,"cost_usd":0.5,"duration_s":120}"#,
            r#"{"session_id":"old","updated_epoch":1700000000,"prs_merged":7}"#,
        ]);
        let c = vs(&[
            r#"{"session_id":"h1","repo":"a/b","number":1,"merged_epoch":1764999000,"ci_red":1,"gate_runs":1,"gate_red":0}"#,
            r#"{"session_id":"h1","repo":"a/b","number":1,"merged_epoch":1764999001,"ci_red":0,"gate_runs":0}"#,
            r#"{"session_id":"r1","repo":"a/b","number":2,"merged_epoch":1764999000,"ci_red":4}"#,
        ]);
        let k = vs(&[r#"{"session_id":"k1","pass":true,"epoch":1764999000}"#]);
        let w = Rows::new(o, c, k, Vec::new()).win(T, 7);
        assert_eq!(key(&w, "sessions"), &v("2"));
        assert_eq!(key(&w, "merged_prs"), &v("2"), "unique by repo and number");
        assert_eq!(key(&w, "revert_rate"), &v("0.5"));
        assert_eq!(key(&w, "cost_per_pr"), &v("2"));
        assert_eq!(
            key(&w, "ci_red_per_pr"),
            &v("0.5"),
            "the runner's CI row is out"
        );
        assert_eq!(key(&w, "first_pass_share"), &v("1"));
        assert_eq!(key(&w, "plan_gate_deny_rate"), &Value::Null);
        assert_eq!(key(&w, "canary_runs"), &v("1"));
        assert_eq!(key(&w, "canary_min_per_task"), &v("2"));
        assert_eq!(w[0].0, "sessions");
        assert_eq!(w.last().map(|x| x.0.as_str()), Some("rework_verified_30d"));
        assert_eq!(w.len(), BETTER.len());
    }

    #[test]
    fn an_outcome_row_slims_to_what_the_windows_read_and_they_read_the_same() {
        let o = vs(&[
            r#"{"session_id":"h1","title":"t","updated_epoch":1764999000,"prs_merged":2,"cost_usd":3,"reverted_7d":1,"corrections":{"interrupts":4,"x":1},"plan_gate":{"denied":1,"exits":2,"y":3},"activity":{"api_messages":9,"tokens":5},"prs":[{"repo":"a/b","rework":{"seen_days":40,"candidate":true,"verified":true,"lines":7}}]}"#,
            r#"{"session_id":"h2","updated_epoch":1764998000,"prs":[{"rework":{"seen_days":40,"candidate":false}},7],"corrections":3}"#,
            r#"{"session_id":"r1","runner":true,"project":"_runner","updated_epoch":1764999000,"prs_merged":5}"#,
            r#"{"session_id":"k1","updated_epoch":1764999000,"cost_usd":0.5,"duration_s":120,"activity":{"api_messages":4}}"#,
        ]);
        let cut: Vec<Value> = o.iter().map(|r| slim(r.clone(), &OUTCOME)).collect();
        assert_eq!(
            cut[0].to_json(),
            r#"{"session_id":"h1","updated_epoch":1764999000,"prs_merged":2,"cost_usd":3,"reverted_7d":1,"corrections":{"interrupts":4},"plan_gate":{"denied":1,"exits":2},"activity":{"api_messages":9},"prs":[{"rework":{"seen_days":40,"candidate":true,"verified":true}}]}"#
        );
        assert_eq!(
            cut[1].to_json(),
            r#"{"session_id":"h2","updated_epoch":1764998000,"prs":[{"rework":{"seen_days":40,"candidate":false}},7],"corrections":3}"#,
            "a value of another shape is kept whole"
        );
        let k = vs(&[r#"{"session_id":"k1","pass":true,"epoch":1764999000}"#]);
        let (full, kept) = (
            Rows::of_slim(o.clone(), Vec::new(), k.clone(), Vec::new()),
            Rows::new(o, Vec::new(), k, Vec::new()),
        );
        for t in [T, T + 8 * 86400, T + 31 * 86400] {
            for d in [7, 28] {
                assert_eq!(full.win(t, d), kept.win(t, d), "win({t}, {d})");
            }
        }
        let w = kept.win(T + 8 * 86400, 7);
        assert_eq!(
            key(&w, "rework_candidate_7d"),
            &v("0.5"),
            "a read field is kept"
        );
    }

    #[test]
    fn a_median_keeps_the_middle_value_as_written() {
        let (a, b, c) = (v("4.0"), v("1"), v("2.50"));
        assert_eq!(median(vec![&a, &b, &c]).to_json(), "2.50");
        assert_eq!(median(vec![&a, &b]).to_json(), "2.5");
        assert_eq!(median(Vec::new()), Value::Null);
    }

    fn grade(limits: &str, counts: &str) -> Grade {
        Grade {
            live: v(r#"{"buzzes":{"7d":3,"28d":"x","n":4,"unserved":1},"owner_debt":2}"#),
            limits: v(limits),
            counts: counts.into(),
            live_keys: "comms-lint kpi: buzzes".into(),
            owner_keys: "owner_debt".into(),
            counted_keys: "board_open sessions".into(),
            past: false,
        }
    }

    #[test]
    fn a_report_grades_each_kpi_and_keeps_a_threshold_as_written() {
        let rows = Rows::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let g = grade(
            r#"{"buzzes_max":2.0,"board_open_min":10,"runner_score_x_min":0.5}"#,
            "board_open=4\nboard_open_short_days=3\nsessions=9\n",
        );
        let r = report(&rows, T, &g);
        let Value::Obj(kv) = &r else { panic!() };
        let names: Vec<&str> = kv.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names[0], "sessions", "a repeated key keeps its first place");
        assert_eq!(
            names[names.len() - 5..],
            [
                "rework_verified_30d",
                "buzzes",
                "runner_score_x",
                "owner_debt",
                "board_open"
            ]
        );
        assert_eq!(
            r.at("buzzes").to_json(),
            r#"{"7d":3,"28d":null,"now":false,"why":"28d: unread: no value and no reason from comms-lint kpi","n":4,"unserved":1,"threshold":2.0,"bound":"max","status":"past"}"#
        );
        assert_eq!(
            r.at("board_open").to_json(),
            r#"{"7d":4,"28d":null,"now":true,"why":"28d: counted at this run, no window","short_days":3,"threshold":10,"bound":"min","status":"past"}"#
        );
        assert_eq!(
            r.at("sessions").to_json(),
            r#"{"7d":9,"28d":null,"now":true,"why":"28d: counted at this run, no window","threshold":null,"bound":null,"status":"-"}"#,
            "the counted-now row took the windowed one's value"
        );
        assert_eq!(r.at("runner_score_x").at("bound"), &v(r#""min""#));
        let t = table(&r, 14);
        assert!(t.starts_with("| KPI | 7d | 28d | threshold | status |\n|---|---|---|---|---|\n"));
        assert!(t.contains("| board_open (now) | 4 (3d of 14) | - | min 10 | past |\n"));
        assert!(t.contains("| buzzes | 3 | - | max 2.0 | past |\n"));
        assert!(t.contains(
            "\nWhy a 7d or 28d reads `-`:\n\n- (now) rows: 28d: counted at this run, no window\n"
        ));
        assert!(t.contains("\n- revert_rate, cost_per_pr: 7d, 28d: no human session merged a PR\n"));
    }

    #[test]
    fn a_fixed_bar_needs_no_threshold_line_and_ignores_one() {
        let g = Grade {
            counted_keys: "dup_pairs worktrees_held".into(),
            ..grade(
                r#"{"worktrees_held_max":99}"#,
                "dup_pairs=1\nworktrees_held=40\n",
            )
        };
        let r = report(
            &Rows::new(Vec::new(), Vec::new(), Vec::new(), Vec::new()),
            T,
            &g,
        );
        assert_eq!(r.at("dup_pairs").at("status"), &v(r#""past""#));
        assert_eq!(r.at("worktrees_held").at("threshold").to_json(), "40");
        assert_eq!(r.at("worktrees_held").at("status"), &v(r#""ok""#));
    }

    #[test]
    fn the_fn_over_cap_bar_steps_down_each_whole_week_and_never_below_0() {
        let bar = |day: i64| fixed_max("fn_over_cap", (20795 + day) * 86400).map(|b| b.to_json());
        for (day, want) in [
            (-30, "504"),
            (6, "504"),
            (7, "484"),
            (14, "464"),
            (9000, "0"),
        ] {
            assert_eq!(bar(day).as_deref(), Some(want), "day {day}");
        }
    }

    #[test]
    fn a_move_is_judged_the_way_better_says() {
        let (a, b, z) = (v("1"), v("2"), v("0"));
        assert_eq!(moved(&a, &b, -1, 0.1), "regressed");
        assert_eq!(moved(&a, &b, 1, 0.1), "improved");
        assert_eq!(moved(&a, &b, 0, 0.1), "-");
        assert_eq!(moved(&a, &v("1.05"), 1, 0.1), "flat");
        assert_eq!(moved(&z, &b, 1, 0.1), "improved");
        assert_eq!(moved(&z, &z, 1, 0.1), "flat");
        assert_eq!(moved(&Value::Null, &b, 1, 0.1), "-");
    }

    #[test]
    fn an_effect_is_pending_until_its_after_window_and_a_rework_lag_have_passed() {
        let rows = Rows::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let e = Effect {
            reference: "x".into(),
            at: T,
            compare: T - 14 * 86400,
            days: 14,
            now: T + 20 * 86400,
            flat: 0.1,
        };
        let r = e.report(&rows);
        let kpis = r.at("kpis").items();
        let verdict = |k: &str| {
            let row = kpis
                .iter()
                .find(|x| x.at("kpi").as_str() == Some(k))
                .expect(k);
            row.at("verdict").text()
        };
        assert_eq!(verdict("sessions"), "-");
        assert_eq!(verdict("rework_candidate_7d"), "pending");
        assert_eq!(r.at("at").text(), clock::utc_z(T));
        assert_eq!(kpis.len(), BETTER.len());
        let text = effect_text(&r);
        assert!(text.starts_with("effect of x at "));
        assert!(text.contains("| sessions | 0 | 0 | - | - | - |\n"));
    }

    #[test]
    fn a_trend_is_one_row_a_day_oldest_first_ending_in_its_tail() {
        let rows = Rows::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let t = trend(&rows, T, 3, |at| {
            vec![("end".into(), Value::Num(at as f64))]
        });
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].at("end"), &Value::Num((T - 2 * 86400) as f64));
        let Value::Obj(kv) = &t[2] else { panic!() };
        assert_eq!(kv[0].0, "date");
        assert_eq!(kv.last().map(|x| x.0.as_str()), Some("end"));
    }

    const MATRIX: &str = r#"{"harness":"claude","since":"2026-12-01","stacks":["rust","bash"],"kinds":["fix","feat"],
            "cells":[{"kind":"fix","stack":"rust","status":"proven","pass":2,"fail":1},{"kind":"fix","stack":"bash","status":"empty","pass":0,"fail":0},
                     {"kind":"feat","stack":"rust","status":"no work"},{"kind":"feat","stack":"bash","status":"excluded","pass":0,"fail":2}],
            "modes":[{"mode":"plan","status":"failing","pass":0,"fail":3,"evidence":"r1"},{"mode":"go","status":"empty","pass":0,"fail":0,"why":"none"}],
            "excluded":[{"stack":"bash","why":"no oracle"},{"kind":"docs","mode":"x","why":"n/a"}]}"#;

    #[test]
    fn matrix_text_matches_jq() {
        let m = v(MATRIX);
        assert_eq!(
            matrix_text(&m),
            "claude since 2026-12-01: P proven, F failing, X excluded, - no work, . empty; n/m is passes of runs\n\
             kind\trust\tbash\n\
             fix\tP 2/3\t.\n\
             feat\t-\tX 0/2\n\
             \n\
             mode plan\tfailing\t0 pass 3 fail\tr1\n\
             mode go\tempty\t0 pass 0 fail\tnone\n\
             excluded bash\tno oracle\n\
             excluded docs\tn/a\n\
             empty: 2\n"
        );
    }

    #[test]
    fn matrix_md_matches_jq() {
        let m = v(MATRIX);
        assert_eq!(
            matrix_md(&m),
            "| Kind | rust | bash |\n\
             |---|---|---|\n\
             | fix | P 2/3 | . |\n\
             | feat | - | X 0/2 |\n\
             \n\
             | Mode | Status | Pass | Fail | Newest |\n\
             |---|---|---|---|---|\n\
             | plan | failing | 0 | 3 | r1 |\n\
             | go | empty | 0 | 0 | none |\n\
             \n\
             Excluded: bash (no oracle); docs (n/a). Empty cells: 2.\n"
        );
    }

    #[test]
    fn kpi_past_names_each_past_kpi() {
        let k = v(
            r#"{"a":{"status":"past","7d":0.5,"bound":"max","threshold":0.2},"b":{"status":"ok"},"c":{"status":"past","7d":null}}"#,
        );
        assert_eq!(
            past(&k).ok().as_deref(),
            Some("a 0.5 (max 0.2)\nc null (null null)\n")
        );
        assert_eq!(
            past(&v(r#"{"b":{"status":"ok"}}"#)).ok().as_deref(),
            Some("")
        );
        assert!(past(&v("[]")).is_err());
    }
}
