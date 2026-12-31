//! agentctl runners (their run ledger) and the other timer-started user units (journald).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::Value;

use super::log::run;
use super::{read_or_empty, Got, Job, LogRef, Paths, Source, State};
use crate::display::Shown;

/// Journald message ids for a unit's job starting, its job finishing, and the unit failing.
const MSG_STARTING: &str = "7d4958e842da4a758f6c1cdc7b36dcc5";
const MSG_FINISHED: &str = "39f53479d3a045ac8e11786248231fbf";
const MSG_FAILED: &str = "d9b373ed55a64feb8242e02dbe79a49c";

pub(crate) const AGENTCTL_PREFIX: &str = "agentctl@";

/// `cmd args` with each line of its stdout handed to `f` as it is read, so an output of any size
/// is never held whole: a week of journald's run records is over 100 MB (the Schedules read, 400
/// MB of agent-web's heap per refresh before, agent-web-bug-bash-1207).
fn run_lines(cmd: &str, args: &[&str], mut f: impl FnMut(&str)) -> Result<(), String> {
    let mut child = fleet_base::spawn(
        Command::new(cmd)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .map_err(|e| format!("{cmd}: {e}"))?;
    let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(format!("{cmd}: no pipe"));
    };
    // stderr drains beside stdout, so a chatty one cannot fill its pipe and stall the read.
    let (read, err) = std::thread::scope(|s| {
        let err = s.spawn(move || {
            let mut e = String::new();
            stderr.read_to_string(&mut e).ok();
            e
        });
        let mut r = BufReader::new(stdout);
        let mut buf = Vec::new();
        let read = loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) => break Ok(()),
                Ok(_) => f(String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r'])),
                Err(e) => break Err(format!("{cmd}: {e}")),
            }
        };
        // A failed read stops the command, so the wait below returns.
        if read.is_err() {
            child.kill().ok();
        }
        (read, err.join().unwrap_or_default())
    });
    let status = child.wait().map_err(|e| format!("{cmd}: {e}"))?;
    read?;
    if !status.success() {
        return Err(format!(
            "{cmd} {}: {}",
            args.first().unwrap_or(&""),
            err.trim()
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Timer {
    activates: String,
    #[serde(default)]
    next: Option<u64>,
}

/// Each timer-activated service and its next start, unix seconds.
pub(super) fn timers_next() -> Result<HashMap<String, i64>, String> {
    let out = run(
        "systemctl",
        &["--user", "list-timers", "--all", "-o", "json"],
    )?;
    parse_timers(&out)
}

/// [`timers_next`] of the active timers only, as `systemctl` answers: a stopped one is not listed,
/// though `--all` lists it with no next start, the same as one whose service is running.
pub(super) fn active_timers_next(
    systemctl: impl FnOnce(&str, &[&str]) -> Result<String, String>,
) -> Result<HashMap<String, i64>, String> {
    let out = systemctl(
        "systemctl",
        &["--user", "list-timers", "--state=active", "-o", "json"],
    )?;
    parse_timers(&out)
}

fn parse_timers(json: &str) -> Result<HashMap<String, i64>, String> {
    let ts: Vec<Timer> = serde_json::from_str(json).map_err(|e| format!("list-timers: {e}"))?;
    Ok(ts
        .into_iter()
        .map(|t| {
            let next = t
                .next
                .filter(|&n| n > 0)
                .map(|n| (n / 1_000_000) as i64)
                .unwrap_or(0);
            (t.activates, next)
        })
        .collect())
}

/// A unit that is running now: its start and its invocation.
struct Live {
    unit: String,
    started: Option<i64>,
    invocation: String,
}

/// `systemctl show` for the active units among `pattern`, in one call.
fn live(pattern: &[&str]) -> Result<Vec<Live>, String> {
    let mut args = vec![
        "--user",
        "list-units",
        "--state=active,activating,deactivating",
        "--no-legend",
        "--plain",
        "-o",
        "json",
    ];
    args.extend_from_slice(pattern);
    let units: Vec<Value> =
        serde_json::from_str(&run("systemctl", &args)?).map_err(|e| format!("list-units: {e}"))?;
    let names: Vec<String> = units
        .iter()
        .filter_map(|u| u["unit"].as_str())
        .filter(|u| u.ends_with(".service"))
        .map(String::from)
        .collect();
    if names.is_empty() {
        return Ok(vec![]);
    }
    let mut show = vec![
        "--user",
        "show",
        "-p",
        "Id,ExecMainStartTimestamp,InvocationID",
        "--timestamp=unix",
    ];
    show.extend(names.iter().map(String::as_str));
    Ok(parse_show(&run("systemctl", &show)?))
}

/// `systemctl show` prints one `Key=value` block per unit, blank-line separated.
fn parse_show(text: &str) -> Vec<Live> {
    text.split("\n\n")
        .filter_map(|block| {
            let kv: HashMap<&str, &str> = block.lines().filter_map(|l| l.split_once('=')).collect();
            Some(Live {
                unit: kv.get("Id")?.to_string(),
                started: kv
                    .get("ExecMainStartTimestamp")
                    .and_then(|v| v.trim_start_matches('@').parse().ok()),
                invocation: kv.get("InvocationID").unwrap_or(&"").to_string(),
            })
        })
        .collect()
}

fn agentctl_name(unit: &str) -> Option<&str> {
    unit.strip_prefix(AGENTCTL_PREFIX)?.strip_suffix(".service")
}

/// One line of agentctl's `runs.jsonl`, also read by `crate::actions` for its failed runs.
#[derive(Deserialize)]
pub(crate) struct LedgerLine {
    /// The agentctl runner the run is of.
    #[serde(rename = "name")]
    pub(crate) runner: String,
    #[serde(default)]
    invocation: String,
    pub(crate) started: Option<i64>,
    pub(crate) finished: i64,
    #[serde(default)]
    pub(crate) result: String,
    #[serde(default)]
    pub(crate) exit: String,
    /// The runner's verdict word: WORKED, STALLED, NOOP.
    #[serde(default, rename = "outcome")]
    pub(crate) verdict: String,
    out: (u64, u64),
    err: (u64, u64),
}

/// Every run in the ledger text, and how many lines could not be read.
pub(crate) fn ledger_lines(text: &str) -> (Vec<LedgerLine>, usize) {
    let mut bad = 0;
    let runs = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let r = serde_json::from_str::<LedgerLine>(l).ok();
            bad += usize::from(r.is_none());
            r
        })
        .collect();
    (runs, bad)
}

/// The runner's verdict (`fleet::word_ok`) when systemd says success, else failed: a verdict
/// that fails fails whatever systemd says, and one that waits is neither passed nor failed.
fn ledger_ok(result: &str, outcome: &str) -> Option<bool> {
    match crate::fleet::word_ok(outcome) {
        Some(false) => Some(false),
        ok if matches!(result, "success" | "") => ok,
        _ => Some(false),
    }
}

/// The ledger's runs that finished since `since`, and how many lines could not be read.
pub(super) fn parse_ledger(text: &str, since: i64) -> (Vec<Job>, usize) {
    let (runs, bad) = ledger_lines(text);
    let mut jobs = vec![];
    for r in runs {
        if r.finished < since {
            continue;
        }
        let mut j = Job::new(Source::Agentctl, &r.runner, State::Done);
        j.ok = ledger_ok(&r.result, &r.verdict);
        j.result = match (r.verdict.as_str(), r.result.as_str()) {
            (o, "success" | "") if !o.is_empty() => o.to_string(),
            (_, res) if !res.is_empty() && res != "success" => {
                format!("{res} exit={}", r.exit)
            }
            _ => r.result.clone(),
        };
        j.started = r.started;
        j.finished = Some(r.finished);
        j.secs = r.started.map(|s| r.finished - s);
        j.log = Some(LogRef::Runner {
            name: r.runner.clone(),
            out: (r.out.0, Some(r.out.1)),
            err: (r.err.0, Some(r.err.1)),
        });
        if !r.invocation.is_empty() {
            j.detail = Shown::note(&format!(
                "inv {}",
                &r.invocation[..r.invocation.len().min(8)]
            ));
        }
        jobs.push(j);
    }
    (jobs, bad)
}

/// Where a running runner's output starts: the `run` sidecar agentctl wrote at its start.
fn run_offsets(paths: &Paths, name: &str) -> (u64, u64) {
    let s = std::fs::read_to_string(paths.agentctl.join(name).join("run")).unwrap_or_default();
    let f: Vec<&str> = s.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
    (n(2), n(3))
}

pub(super) fn agentctl(paths: &Paths, since: i64, at: i64) -> Got {
    let mut errors = vec![];
    let ledger = paths.agentctl.join("runs.jsonl");
    let (mut jobs, bad) = match read_or_empty(&ledger) {
        Ok(t) => parse_ledger(&t, since),
        Err(e) => {
            errors.push(e);
            (vec![], 0)
        }
    };
    if bad > 0 {
        errors.push(format!(
            "{bad} unreadable line(s) in {} skipped",
            ledger.display()
        ));
    }
    match live(&["agentctl@*.service"]) {
        Ok(ls) => {
            for l in ls {
                let Some(name) = agentctl_name(&l.unit) else {
                    continue;
                };
                let mut j = Job::new(Source::Agentctl, name, State::Running);
                j.started = l.started;
                j.secs = l.started.map(|s| at - s);
                let (o, e) = run_offsets(paths, name);
                j.log = Some(LogRef::Runner {
                    name: name.to_string(),
                    out: (o, None),
                    err: (e, None),
                });
                if !l.invocation.is_empty() {
                    j.detail = Shown::note(&format!(
                        "inv {}",
                        &l.invocation[..l.invocation.len().min(8)]
                    ));
                }
                jobs.push(j);
            }
        }
        Err(e) => errors.push(e),
    }
    (jobs, errors)
}

/// One invocation's journald records, folded.
#[derive(Default, Clone)]
struct Inv {
    unit: String,
    started: Option<i64>,
    finished: Option<i64>,
    job_result: Option<String>,
    unit_result: Option<String>,
}

/// Fold one journald JSON record `l` into the run of `units` it belongs to, keyed by invocation.
fn fold_journal(invs: &mut HashMap<String, Inv>, l: &str, units: &HashSet<String>) {
    let Ok(v) = serde_json::from_str::<Value>(l) else {
        return;
    };
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let (unit, id) = (s("USER_UNIT"), s("USER_INVOCATION_ID"));
    if id.is_empty() || !units.contains(&unit) {
        return;
    }
    let ts = v["__REALTIME_TIMESTAMP"]
        .as_str()
        .and_then(|t| t.parse::<i64>().ok())
        .map(|us| us / 1_000_000);
    let e = invs.entry(id).or_default();
    e.unit = unit;
    match v["MESSAGE_ID"].as_str().unwrap_or("") {
        MSG_STARTING => e.started = ts,
        MSG_FINISHED => {
            e.finished = ts;
            e.job_result = Some(s("JOB_RESULT"));
        }
        MSG_FAILED => {
            e.finished = e.finished.or(ts);
            e.unit_result = Some(s("UNIT_RESULT"));
        }
        _ => {}
    }
}

/// The runs among the folded invocations that finished since `since`. A start before `since`
/// is dropped, so a run across the window's edge reads the same from a warm cache as from a cold
/// read (which never sees its start).
fn journal_jobs(invs: &HashMap<String, Inv>, since: i64) -> Vec<Job> {
    invs.iter()
        .filter_map(|(id, i)| {
            // A start with no end is either running (listed from systemd) or cut off by the
            // journal's own retention; neither is a finished run.
            let fin = i.finished.filter(|&f| f >= since)?;
            let started = i.started.filter(|&s| s >= since);
            let name = i
                .unit
                .strip_suffix(".service")
                .unwrap_or(&i.unit)
                .to_string();
            let mut j = Job::new(Source::Timer, name, State::Done);
            let failed =
                i.unit_result.is_some() || i.job_result.as_deref().is_some_and(|r| r != "done");
            j.ok = Some(!failed);
            j.result = match (&i.unit_result, &i.job_result) {
                (Some(u), _) => u.clone(),
                (None, Some(r)) if r == "done" => "ok".into(),
                (None, Some(r)) => r.clone(),
                (None, None) => "failed".into(),
            };
            j.started = started;
            j.finished = Some(fin);
            j.secs = started.map(|s| fin - s);
            j.log = Some(LogRef::Journal {
                invocation: id.clone(),
            });
            Some(j)
        })
        .collect()
}

/// journalctl's argv for the start, finish and failure records of `units` since `since`. The
/// unit matches OR with each other and AND with the message ids, so journald drops the other
/// units' records (the agentctl@ runs, which their ledger covers) before they are printed.
fn journal_args(since: i64, units: &HashSet<String>) -> Vec<String> {
    let mut units: Vec<&String> = units.iter().collect();
    units.sort();
    let mut args: Vec<String> = [
        "--user",
        "-q",
        "-o",
        "json",
        "--output-fields=MESSAGE_ID,USER_UNIT,USER_INVOCATION_ID,JOB_RESULT,UNIT_RESULT",
    ]
    .map(String::from)
    .into();
    args.extend(["--since".to_string(), format!("@{since}")]);
    args.extend([MSG_STARTING, MSG_FINISHED, MSG_FAILED].map(|m| format!("MESSAGE_ID={m}")));
    args.extend(units.into_iter().map(|u| format!("USER_UNIT={u}")));
    args
}

/// How far before the last read the next one starts, so a record journald wrote while that read
/// ran is not missed. Re-read records fold to the same invocation, so the overlap costs nothing.
const JOURNAL_OVERLAP_SECS: i64 = 30; // mechanism: journald's write lag, no operator choice

/// How long the cache lives before a full read rebuilds it, so a record the incremental reads
/// missed (a clock step, a late write) does not stay missing.
const JOURNAL_REBUILD_SECS: i64 = 3600; // mechanism: the self-heal period of a cache, no operator choice

/// The folded runs of the last journald reads. A read of 24h of the timer units' records cost 14
/// of 90 CPU-s in a 60 s window of the hub (every run marker write re-read the window), so the
/// next read asks journald only for what is new since this one and folds it in.
struct JournalCache {
    units: HashSet<String>,
    /// The widest window any read asked for: the cache keeps that much, so a narrower read is
    /// served from it and the two never evict each other.
    window: i64,
    /// When the cache began with a full read.
    built: i64,
    /// When the last read began: the records written before it are all in `invs`.
    read_at: i64,
    invs: HashMap<String, Inv>,
}

impl JournalCache {
    /// Whether a read of `window` seconds ending `at` for `units` can start from this cache.
    fn serves(&self, window: i64, at: i64, units: &HashSet<String>) -> bool {
        &self.units == units
            && window <= self.window
            && at >= self.read_at
            && at - self.built < JOURNAL_REBUILD_SECS
    }

    /// Forget the runs that ended (or, unfinished, began) before the window `at` closes on.
    fn prune(&mut self, at: i64) {
        let from = at - self.window;
        self.invs
            .retain(|_, i| i.finished.or(i.started).is_none_or(|t| t >= from));
    }
}

/// The cache between reads, held for the whole of a read so a second reader waits and then
/// starts from what the first folded, never a full read of its own.
static JOURNAL: std::sync::Mutex<Option<JournalCache>> = std::sync::Mutex::new(None);

/// The finished runs of `units` since `since`: the cache in `slot` (or a new one) plus what
/// `read(from, invs)` folds in from journald's records since `from`. A failed read keeps what the
/// cache had, with its read time unmoved, so the next one asks for the same span again.
fn refresh(
    slot: &mut Option<JournalCache>,
    since: i64,
    at: i64,
    units: &HashSet<String>,
    read: impl FnOnce(i64, &mut HashMap<String, Inv>) -> Result<(), String>,
) -> Result<Vec<Job>, String> {
    let wanted = at - since;
    let prior = slot.take();
    let window = prior.as_ref().map_or(wanted, |c| c.window.max(wanted));
    let reused = prior.as_ref().is_some_and(|c| c.serves(wanted, at, units));
    let mut c = match prior {
        Some(c) if reused => c,
        _ => JournalCache {
            units: units.clone(),
            window,
            built: at,
            read_at: at,
            invs: HashMap::new(),
        },
    };
    let from = if reused {
        c.read_at - JOURNAL_OVERLAP_SECS
    } else {
        at - c.window
    };
    match read(from, &mut c.invs) {
        Ok(()) => {
            c.read_at = at;
            c.prune(at);
            let jobs = journal_jobs(&c.invs, since);
            *slot = Some(c);
            Ok(jobs)
        }
        Err(e) => {
            if reused {
                *slot = Some(c);
            }
            Err(e)
        }
    }
}

/// The finished runs of `units` since `since`, from the cache plus what journald holds since the
/// last read.
fn finished_runs(since: i64, at: i64, units: &HashSet<String>) -> Result<Vec<Job>, String> {
    // With no unit to match, journalctl would read every unit's records and keep none.
    if units.is_empty() {
        return Ok(vec![]);
    }
    let mut slot = JOURNAL.lock().unwrap_or_else(|p| p.into_inner());
    refresh(&mut slot, since, at, units, |from, invs| {
        let args = journal_args(from, units);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run_lines("journalctl", &args, |l| fold_journal(invs, l, units))
    })
}

pub(super) fn timers(since: i64, at: i64) -> Got {
    let next = match timers_next() {
        Ok(n) => n,
        Err(e) => return (vec![], vec![e]),
    };
    // agentctl@ runs come from their own ledger, which outlives the journal.
    let units: HashSet<String> = next
        .into_keys()
        .filter(|u| !u.starts_with(AGENTCTL_PREFIX))
        .collect();
    let mut errors = vec![];
    let mut jobs = vec![];
    match finished_runs(since, at, &units) {
        Ok(j) => jobs = j,
        Err(e) => errors.push(e),
    }
    let patterns: Vec<&str> = units.iter().map(String::as_str).collect();
    if !patterns.is_empty() {
        match live(&patterns) {
            Ok(ls) => jobs.extend(ls.into_iter().map(|l| {
                let name = l.unit.strip_suffix(".service").unwrap_or(&l.unit);
                let mut j = Job::new(Source::Timer, name, State::Running);
                j.started = l.started;
                j.secs = l.started.map(|s| at - s);
                if !l.invocation.is_empty() {
                    j.log = Some(LogRef::Journal {
                        invocation: l.invocation,
                    });
                }
                j
            })),
            Err(e) => errors.push(e),
        }
    }
    (jobs, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs of the timer-started `units` from journald's JSON records, keyed by invocation.
    fn parse_journal(text: &str, units: &HashSet<String>) -> Vec<Job> {
        let mut invs = HashMap::new();
        for l in text.lines() {
            fold_journal(&mut invs, l, units);
        }
        journal_jobs(&invs, 0)
    }

    fn inv(started: Option<i64>, finished: Option<i64>) -> Inv {
        Inv {
            unit: "a.service".into(),
            started,
            finished,
            ..Default::default()
        }
    }

    fn units() -> HashSet<String> {
        ["a.service".to_string()].into()
    }

    /// A reader that folds one finished run per call and records where each read began.
    fn reader<'a>(
        froms: &'a std::cell::RefCell<Vec<i64>>,
        runs: &'a [(&'a str, i64, i64)],
    ) -> impl FnOnce(i64, &mut HashMap<String, Inv>) -> Result<(), String> + 'a {
        move |from, invs| {
            froms.borrow_mut().push(from);
            for (id, s, f) in runs {
                invs.insert(id.to_string(), inv(Some(*s), Some(*f)));
            }
            Ok(())
        }
    }

    const DAY: i64 = 86_400;

    #[test]
    fn a_second_read_asks_journald_only_for_what_is_new() {
        let (mut slot, froms) = (None, std::cell::RefCell::new(vec![]));
        let t = 1_000_000;
        let first = refresh(
            &mut slot,
            t - DAY,
            t,
            &units(),
            reader(&froms, &[("a", t - 500, t - 400)]),
        );
        assert_eq!(first.unwrap().len(), 1);
        let second = refresh(
            &mut slot,
            t + 60 - DAY,
            t + 60,
            &units(),
            reader(&froms, &[("b", t + 10, t + 20)]),
        );
        assert_eq!(second.unwrap().len(), 2, "the run read before is kept");
        assert_eq!(*froms.borrow(), [t - DAY, t - JOURNAL_OVERLAP_SECS]);
    }

    #[test]
    fn a_narrow_read_is_served_by_a_wide_cache_and_never_evicts_it() {
        let (mut slot, froms) = (None, std::cell::RefCell::new(vec![]));
        let t = 10_000_000;
        let runs = [
            ("old", t - 3 * DAY, t - 3 * DAY + 5),
            ("new", t - 100, t - 90),
        ];
        let week = refresh(&mut slot, t - 7 * DAY, t, &units(), reader(&froms, &runs)).unwrap();
        assert_eq!(week.len(), 2);
        let day = refresh(
            &mut slot,
            t + 60 - DAY,
            t + 60,
            &units(),
            reader(&froms, &[]),
        )
        .unwrap();
        assert_eq!(day.len(), 1, "the 24h read shows only its own window");
        let week = refresh(
            &mut slot,
            t + 120 - 7 * DAY,
            t + 120,
            &units(),
            reader(&froms, &[]),
        )
        .unwrap();
        assert_eq!(week.len(), 2, "the week read still has days 2 to 7");
        assert_eq!(froms.borrow().len(), 3);
        assert_eq!(
            froms.borrow()[1],
            t - JOURNAL_OVERLAP_SECS,
            "one full read, then two small"
        );
    }

    #[test]
    fn a_wider_read_or_other_units_or_an_old_cache_read_in_full() {
        let (mut slot, froms) = (None, std::cell::RefCell::new(vec![]));
        let t = 1_000_000;
        refresh(&mut slot, t - DAY, t, &units(), reader(&froms, &[])).unwrap();
        refresh(
            &mut slot,
            t + 1 - 2 * DAY,
            t + 1,
            &units(),
            reader(&froms, &[]),
        )
        .unwrap();
        let more: HashSet<String> = ["a.service".to_string(), "b.service".to_string()].into();
        refresh(&mut slot, t + 2 - DAY, t + 2, &more, reader(&froms, &[])).unwrap();
        let late = t + JOURNAL_REBUILD_SECS + 10;
        refresh(&mut slot, late - DAY, late, &more, reader(&froms, &[])).unwrap();
        // Each of the four reads began at the start of its window (the widest the cache kept).
        let f = froms.borrow();
        assert_eq!(f[0], t - DAY);
        assert_eq!(f[1], t + 1 - 2 * DAY);
        assert_eq!(
            f[2],
            t + 2 - 2 * DAY,
            "the window never narrows on a rebuild"
        );
        assert_eq!(f[3], late - 2 * DAY);
    }

    #[test]
    fn a_failed_read_keeps_the_cache_and_does_not_move_its_read_time() {
        let (mut slot, froms) = (None, std::cell::RefCell::new(vec![]));
        let t = 1_000_000;
        refresh(
            &mut slot,
            t - DAY,
            t,
            &units(),
            reader(&froms, &[("a", t - 50, t - 40)]),
        )
        .unwrap();
        let e = refresh(&mut slot, t + 60 - DAY, t + 60, &units(), |_, _| {
            Err("boom".into())
        });
        assert_eq!(e.unwrap_err(), "boom");
        let again = refresh(
            &mut slot,
            t + 120 - DAY,
            t + 120,
            &units(),
            reader(&froms, &[]),
        )
        .unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(*froms.borrow(), [t - DAY, t - JOURNAL_OVERLAP_SECS]);
    }

    #[test]
    fn a_run_across_the_window_edge_reads_the_same_warm_or_cold() {
        let mut invs = HashMap::new();
        invs.insert("x".to_string(), inv(Some(90), Some(110)));
        let j = journal_jobs(&invs, 100);
        assert_eq!(j.len(), 1);
        assert_eq!((j[0].started, j[0].secs), (None, None));
    }

    #[test]
    fn a_start_and_its_end_fold_to_one_run_across_overlapping_reads() {
        let line = |msg: &str, ts: i64| {
            format!(
                r#"{{"MESSAGE_ID":"{msg}","USER_UNIT":"a.service","USER_INVOCATION_ID":"i1","JOB_RESULT":"done","__REALTIME_TIMESTAMP":"{}"}}"#,
                ts * 1_000_000
            )
        };
        let mut invs = HashMap::new();
        fold_journal(&mut invs, &line(MSG_STARTING, 990), &units());
        assert!(
            journal_jobs(&invs, 0).is_empty(),
            "a start with no end is not a finished run"
        );
        fold_journal(&mut invs, &line(MSG_STARTING, 990), &units());
        fold_journal(&mut invs, &line(MSG_FINISHED, 1010), &units());
        let jobs = journal_jobs(&invs, 0);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].secs, Some(20));
    }

    #[test]
    fn ledger_lines_become_runs_and_a_corrupt_line_is_counted_not_fatal() {
        let text = r#"{"name":"dream","invocation":"abcdef0123456789","started":100,"finished":940,"result":"success","exit":"0","outcome":"WORKED","out":[0,50],"err":[0,0]}
{"name":"dream","invocation":"x","started":1000,"finished":1060,"result":"exit-code","exit":"1","outcome":"STALLED","out":[50,80],"err":[0,9]}
{"name":"broken","started":
not json at all
{"name":"old","invocation":"","started":1,"finished":2,"result":"success","exit":"0","outcome":"NOOP","out":[0,0],"err":[0,0]}
"#;
        let (jobs, bad) = parse_ledger(text, 50);
        assert_eq!(bad, 2);
        assert_eq!(jobs.len(), 2, "the run before the window is dropped");
        assert_eq!(jobs[0].result, "WORKED");
        assert_eq!(jobs[0].ok, Some(true));
        assert_eq!(jobs[0].secs, Some(840));
        assert_eq!(jobs[1].result, "exit-code exit=1");
        assert_eq!(jobs[1].ok, Some(false));
        assert_eq!(
            jobs[1].log,
            Some(LogRef::Runner {
                name: "dream".into(),
                out: (50, Some(80)),
                err: (0, Some(9))
            })
        );
    }

    #[test]
    fn a_success_the_runner_called_stalled_is_a_failure() {
        assert_eq!(ledger_ok("success", "STALLED"), Some(false));
        assert_eq!(ledger_ok("success", "NOOP"), Some(true));
        assert_eq!(ledger_ok("timeout", "WORKED"), Some(false));
    }

    #[test]
    fn a_blocked_run_is_neither_passed_nor_failed_unless_systemd_failed_it() {
        assert_eq!(ledger_ok("success", "BLOCKED"), None);
        assert_eq!(ledger_ok("", "BLOCKED"), None);
        assert_eq!(ledger_ok("timeout", "BLOCKED"), Some(false));
    }

    #[test]
    fn a_command_s_lines_stream_and_a_failure_carries_its_stderr() {
        let mut got = vec![];
        run_lines("printf", &["a\\nb\\r\\n\\nc"], |l| got.push(l.to_string())).unwrap();
        assert_eq!(got, ["a", "b", "", "c"]);
        let e = run_lines("sh", &["-c", "echo out; echo why >&2; exit 3"], |_| {}).unwrap_err();
        assert_eq!(e, "sh -c: why");
        assert!(run_lines("/no/such/cmd", &[], |_| {}).is_err());
    }

    #[test]
    fn the_journal_read_asks_only_for_the_timers_units() {
        let units: HashSet<String> = ["b.service", "a.service"].map(String::from).into();
        let args = journal_args(100, &units);
        let want = [
            "--since".to_string(),
            "@100".to_string(),
            format!("MESSAGE_ID={MSG_STARTING}"),
            format!("MESSAGE_ID={MSG_FINISHED}"),
            format!("MESSAGE_ID={MSG_FAILED}"),
            "USER_UNIT=a.service".to_string(),
            "USER_UNIT=b.service".to_string(),
        ];
        assert!(args.ends_with(&want), "{args:?}");
    }

    #[test]
    fn journal_records_fold_by_invocation() {
        let units: HashSet<String> = ["git-sync-notes.service".to_string()].into_iter().collect();
        let rec = |mid: &str, inv: &str, t: i64, extra: &str| {
            format!(
                r#"{{"MESSAGE_ID":"{mid}","USER_UNIT":"git-sync-notes.service","USER_INVOCATION_ID":"{inv}","__REALTIME_TIMESTAMP":"{}"{extra}}}"#,
                t * 1_000_000
            )
        };
        let text = [
            rec(MSG_STARTING, "a", 100, ""),
            rec(MSG_FINISHED, "a", 103, r#","JOB_RESULT":"done""#),
            rec(MSG_STARTING, "b", 200, ""),
            rec(MSG_FAILED, "b", 290, r#","UNIT_RESULT":"timeout""#),
            rec(MSG_FINISHED, "b", 291, r#","JOB_RESULT":"failed""#),
            rec(MSG_STARTING, "c", 300, ""),
            r#"{"MESSAGE_ID":"39f53479d3a045ac8e11786248231fbf","USER_UNIT":"other.service","USER_INVOCATION_ID":"d"}"#.into(),
        ]
        .join("\n");
        let mut jobs = parse_journal(&text, &units);
        jobs.sort_by_key(|j| j.started);
        assert_eq!(jobs.len(), 2, "c has not finished, d is not a timer's unit");
        assert_eq!(
            (jobs[0].ok, jobs[0].result.as_str(), jobs[0].secs),
            (Some(true), "ok", Some(3))
        );
        assert_eq!(
            (jobs[1].ok, jobs[1].result.as_str()),
            (Some(false), "timeout")
        );
        assert_eq!(jobs[1].job, "git-sync-notes");
    }

    #[test]
    fn show_blocks_parse() {
        let l = parse_show("Id=a.service\nInvocationID=ff\nExecMainStartTimestamp=@17\n\nId=b.service\nExecMainStartTimestamp=\n");
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].unit.as_str(), l[0].started, l[0].invocation.as_str()),
            ("a.service", Some(17), "ff")
        );
        assert_eq!(l[1].started, None);
    }

    #[test]
    fn a_stopped_timer_is_not_among_the_active_ones() {
        // As systemd lists them: a running service's timer and a stopped one both have no next.
        let row = |name: &str| {
            format!(r#"{{"next":null,"unit":"{name}.timer","activates":"{name}.service"}}"#)
        };
        let t = active_timers_next(|_, args| {
            Ok(match args.contains(&"--state=active") {
                true => format!("[{}]", row("running")),
                false => format!("[{},{}]", row("running"), row("stopped")),
            })
        })
        .unwrap();
        assert_eq!(t.get("running.service"), Some(&0));
        assert_eq!(t.get("stopped.service"), None);
    }

    #[test]
    fn timers_parse_microseconds() {
        let t = parse_timers(r#"[{"next":1793726160000000,"unit":"x.timer","activates":"x.service"},{"next":null,"unit":"y.timer","activates":"y.service"}]"#).unwrap();
        assert_eq!(t["x.service"], 1_793_726_160);
        assert_eq!(t["y.service"], 0);
    }
}
