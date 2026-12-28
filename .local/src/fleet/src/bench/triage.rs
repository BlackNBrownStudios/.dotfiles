//! The reds helpers fleet-triage calls that read files or the lines native/reds hands them: the
//! stderr error signatures of the runners' logs (triage_log_rows' rows and log_recent's keys, one
//! aggregation for both), the failed units' rows and resets, the cc:red_now rows another host
//! watches, the queue items as one array and a watch's last trip.
//! native/reds/live.rs makes the reads that run other programs (log_lines' runs ledger and byte
//! ranges, failed_units' systemctl, the Prometheus and agent-queue reads). The log lines are bytes, as the awk and sed read them: a stderr log need
//! not be UTF-8, and its sample is cut at a byte, as `cut -c` cuts.

use super::routes::{is_space, lines_of, listed, tab_read, watch_key, Ctx};
use super::watch::{self, Sed};
use crate::board_keys::BOARD_KEY_ERE;
use crate::clock::c_space;
use crate::ere::Ere;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::SystemTime;

/// log_sig: the 8-hex signature a fix(logs) row key carries, of `<runner> TAB <normalized line>`.
fn log_sig(runner: &[u8], norm: &[u8]) -> String {
    let text = [runner, b"\t", norm].concat();
    crate::sha1::hex(&text)[..8].to_string()
}

/// The row key of a fix(logs) row: `fix(logs): <runner> error <log_sig>:`.
fn row_key(runner: &[u8], norm: &[u8]) -> Vec<u8> {
    let sig = log_sig(runner, norm);
    [
        &b"fix(logs): "[..],
        runner,
        b" error ",
        sig.as_bytes(),
        b":",
    ]
    .concat()
}

/// Lines joined, each with its newline.
fn joined(lines: Vec<Vec<u8>>) -> Vec<u8> {
    lines
        .into_iter()
        .flat_map(|l| l.into_iter().chain(*b"\n"))
        .collect()
}

/// One error signature: how many runs logged it, whether one of its runner's newest runs did,
/// and the first line it was seen as.
struct Sig {
    runs: usize,
    newest: bool,
    sample: Vec<u8>,
}

/// What log_lines read: the readable runs of each runner, and each signature by runner and line.
pub struct Logs {
    runs: BTreeMap<Vec<u8>, usize>,
    sigs: BTreeMap<(Vec<u8>, Vec<u8>), Sig>,
}

/// log_lines' output, read as the awk read it: a line of two fields is a run (`<name> TAB <err
/// start>`, oldest first), any other line an error (`<name> TAB <err start> TAB <normalized> TAB
/// <line>`). A signature counts each run (by its err start) once, and is newest when one of its
/// runner's newest `recur` runs logged it.
pub fn logs(text: &[u8], recur: usize) -> Logs {
    type Seen<'a> = (BTreeSet<&'a [u8]>, &'a [u8]);
    let mut starts: BTreeMap<&[u8], Vec<&[u8]>> = BTreeMap::new();
    let mut seen: BTreeMap<(&[u8], &[u8]), Seen> = BTreeMap::new();
    for line in text.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let f: Vec<&[u8]> = line.split(|&b| b == b'\t').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or_default();
        if f.len() == 2 {
            starts.entry(at(0)).or_default().push(at(1));
            continue;
        }
        let (runs, _) = seen
            .entry((at(0), at(2)))
            .or_insert_with(|| (BTreeSet::new(), at(3)));
        runs.insert(at(1));
    }
    let sigs = seen
        .into_iter()
        .map(|((name, norm), (logged, sample))| {
            let runs = starts.get(name).map_or(&[][..], Vec::as_slice);
            let newest = runs[runs.len().saturating_sub(recur)..]
                .iter()
                .any(|s| logged.contains(s));
            let sig = Sig {
                runs: logged.len(),
                newest,
                sample: sample.to_vec(),
            };
            ((name.to_vec(), norm.to_vec()), sig)
        })
        .collect();
    Logs {
        runs: starts
            .into_iter()
            .map(|(n, s)| (n.to_vec(), s.len()))
            .collect(),
        sigs,
    }
}

/// A sample as a row shows it: a leading `[...]` stamp and the space after it dropped, a `#`
/// (a tag on the board) as `no.`, cut to 80 bytes.
fn sample(line: &[u8]) -> Vec<u8> {
    let mut s = line;
    if s.first() == Some(&b'[') {
        if let Some(end) = s.iter().position(|&b| b == b']') {
            s = &s[end + 1..];
            let skip = s.iter().take_while(|&&b| c_space(b)).count();
            s = &s[skip..];
        }
    }
    let mut out = Vec::with_capacity(s.len());
    for &b in s {
        if b == b'#' {
            out.extend_from_slice(b"no.");
        } else {
            out.push(b);
        }
    }
    out.truncate(80);
    out
}

// A why part or log line shorter than this is a bare word or `exit N`, in too many lines to name
// one fault, so it folds nothing.
const FOLD_MIN: usize = 16; // mechanism: shorter text names no one fault

/// A runner's recorded failure why, as a log line folds on it: the newest `outcome=FAILED` or
/// `outcome=STALLED` line of `<sd>/<runner>/activity.log`, from its first `why: ` on (else from
/// after the outcome word), split at ` | ` and `; ` into parts, each log_norm'd and lowercased.
/// None read: no parts. The newest such line whatever the runner's verdict now, so a log line
/// folds the same before and after the runner's next pass.
pub fn runner_why(sd: &Path, runner: &[u8], norm: &Sed) -> Vec<Vec<u8>> {
    let log = sd
        .join(String::from_utf8_lossy(runner).as_ref())
        .join("activity.log");
    let Ok(b) = std::fs::read(log) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&b);
    let Some(line) = text
        .lines()
        .rev()
        .find(|l| l.contains("outcome=FAILED") || l.contains("outcome=STALLED"))
    else {
        return Vec::new();
    };
    let why = match line.find("why: ") {
        Some(i) => &line[i + 5..],
        None => line
            .split_once("outcome=")
            .map_or("", |(_, r)| r.split_once(' ').map_or("", |(_, w)| w)),
    };
    why.split(" | ")
        .flat_map(|p| p.split("; "))
        .map(|p| norm.run(p).to_ascii_lowercase().into_bytes())
        .filter(|p| p.len() >= FOLD_MIN)
        .collect()
}

/// Whether a log signature's normalized line names the fault a why part names: one holds the
/// other, the shorter of FOLD_MIN bytes or more.
fn folds(norm: &[u8], parts: &[Vec<u8>]) -> bool {
    let norm = norm.to_ascii_lowercase();
    let holds = |a: &[u8], b: &[u8]| a.windows(b.len()).any(|w| w == b);
    norm.len() >= FOLD_MIN && parts.iter().any(|p| holds(&norm, p) || holds(p, &norm))
}

impl Logs {
    /// triage_log_rows: key, text and priority (tab-separated) for each signature seen in `recur`
    /// or more runs, one of them among its runner's newest `recur`; #high at twice that. A
    /// signature whose line names its runner's recorded failure why (`why`, runner_why) is a symptom
    /// of that runner's fault: a 4th column names the runner's row (triage_route's fault), so one
    /// fault is one board row. Sorted, one a line.
    pub fn rows(&self, recur: usize, why: impl Fn(&[u8]) -> Vec<Vec<u8>>) -> Vec<u8> {
        let mut whys: BTreeMap<&[u8], Vec<Vec<u8>>> = BTreeMap::new();
        let mut rows: Vec<Vec<u8>> = self
            .sigs
            .iter()
            .filter(|(_, s)| s.runs >= recur && s.newest)
            .map(|((name, norm), s)| {
                let key = row_key(name, norm);
                let pri: &[u8] = if s.runs >= recur * 2 {
                    b"#high"
                } else {
                    b"#low"
                };
                let parts = whys.entry(name).or_insert_with(|| why(name));
                let fault = match folds(norm, parts) {
                    true => [&b"\tfix(runner): "[..], name, b" is"].concat(),
                    false => Vec::new(),
                };
                [
                    &key[..],
                    b"\t",
                    &key,
                    b" ",
                    &sample(&s.sample),
                    b"\t",
                    pri,
                    &fault,
                ]
                .concat()
            })
            .collect();
        rows.sort();
        joined(rows)
    }

    /// log_recent: `runner <name>` for each runner with `recur` or more readable runs, and the
    /// row key of each signature one of its runner's newest runs logged, lowercased as board keys
    /// are. Sorted, one a line.
    pub fn recent(&self, recur: usize) -> Vec<u8> {
        let runners = self
            .runs
            .iter()
            .filter(|(_, &n)| n >= recur)
            .map(|(name, _)| [&b"runner "[..], name].concat());
        let keys = self
            .sigs
            .iter()
            .filter(|(_, s)| s.newest)
            .map(|((name, norm), _)| row_key(name, norm));
        let mut out: Vec<Vec<u8>> = runners
            .chain(keys)
            .map(|l| l.to_ascii_lowercase())
            .collect();
        out.sort();
        joined(out)
    }
}

/// triage-verdict-at (runner_verdict_at): the epoch of the newest reading a runner red rests on, with
/// its newline. A `fix(runner): <name> ..` row: when `<sd>/<name>/last-outcome` was written. A
/// fix(logs) row: when the newest run that logged its signature finished, of log_lines' lines in
/// `text` (log_last) and that run's `<sd>/runs.jsonl` record. Nothing for any other row, or when
/// nothing can be read. causes.rs holds a merged fix that closed after it until a later reading
/// says it failed, at most TRIAGE_PROVES_MAX. 2026-12-20 (ar-10743): a fix(logs) row clears only once
/// its runner's newest BENCH_GUARD_RECUR runs are clean, so #6444's tmp-gc fix, merged at 05:53Z, had
/// one clean hourly run of two at 06:33Z and was escalated as a fix that did not hold.
pub fn verdict_at(sd: &Path, key: &[u8], text: &[u8]) -> Vec<u8> {
    let at = if let Some(rest) = key.strip_prefix(b"fix(runner): ") {
        let name = rest.split(|&b| b == b' ').next().unwrap_or_default();
        std::fs::metadata(
            sd.join(String::from_utf8_lossy(name).as_ref())
                .join("last-outcome"),
        )
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as f64)
    } else if key.to_ascii_lowercase().starts_with(b"fix(logs): ") {
        log_last(text, key).and_then(|(name, start)| run_finished(sd, &name, start))
    } else {
        None
    };
    at.map_or_else(Vec::new, |t| format!("{}\n", t as i64).into_bytes())
}

/// Of log_lines' lines (oldest first), the runner and err start of the newest run that logged the
/// signature of `key`, a fix(logs) row key in any case.
fn log_last(text: &[u8], key: &[u8]) -> Option<(String, f64)> {
    let key = key.to_ascii_lowercase();
    let mut last = None;
    for line in text.split(|&b| b == b'\n') {
        let f: Vec<&[u8]> = line.split(|&b| b == b'\t').collect();
        if f.len() >= 3 && row_key(f[0], f[2]).to_ascii_lowercase() == key {
            last = Some((f[0], f[1]));
        }
    }
    let (name, start) = last?;
    let start = String::from_utf8_lossy(start).parse().ok()?;
    Some((String::from_utf8_lossy(name).into_owned(), start))
}

/// The `finished` of the newest run of `name` in `<sd>/runs.jsonl` whose err range starts at `start`
/// and is not empty: the run that logged a line there, since a run with no stderr just before it
/// shares its start.
fn run_finished(sd: &Path, name: &str, start: f64) -> Option<f64> {
    use crate::json::{self, Value};
    let ledger = std::fs::read_to_string(sd.join("runs.jsonl")).ok()?;
    json::stream(&ledger)
        .filter_map(|r| r.ok().map(|(v, _)| v))
        .filter(|r| matches!(r, Value::Obj(_)) && r.at("name").as_str() == Some(name))
        .filter(|r| {
            let e = r.at("err").items();
            let n = |i: usize| e.get(i).and_then(Value::as_f64);
            n(0) == Some(start) && n(1).is_some_and(|b| b > start)
        })
        .filter_map(|r| r.at("finished").as_f64())
        .last()
}

/// unit_reset_why: why a failed unit has nothing left to fix but its failed state, `None` when
/// it has a cause to fix. A transient service is a systemd-run job of any name, auto (run-u<N>)
/// or --unit (hd-proof-ucp-3449, ar-6975).
fn unit_reset_why(unit: &str, load: &str, transient: &str) -> Option<&'static str> {
    if load == "not-found" {
        Some("the unit file is gone")
    } else if unit.ends_with(".service") && transient == "yes" {
        Some("a hand systemd-run with no --collect")
    } else {
        None
    }
}

/// failed_units' lines, `<unit> TAB <Result> TAB <LoadState> TAB <Transient>`, as
/// (unit, Result or `unknown`, LoadState, Transient); a line with no unit is none.
fn units(text: &str) -> impl Iterator<Item = (&str, &str, &str, &str)> {
    text.lines().filter_map(|l| {
        let mut f = l.splitn(4, '\t');
        let u = f.next().filter(|u| !u.is_empty())?;
        let res = f.next().filter(|r| !r.is_empty()).unwrap_or("unknown");
        Some((u, res, f.next().unwrap_or(""), f.next().unwrap_or("")))
    })
}

/// The runner a unit runs, `agentctl@<r>.service` or `agentctl-missed@<r>.service`, when it is one.
fn unit_runner(unit: &str) -> Option<&str> {
    let rest = unit
        .strip_prefix("agentctl@")
        .or_else(|| unit.strip_prefix("agentctl-missed@"))?;
    rest.strip_suffix(".service").filter(|r| !r.is_empty())
}

/// triage_rows' unit rows: a #high fix(unit) row for each failed unit, its reset why as a
/// suffix, less the units in `gone` (the ones triage_reset_gone cleared, or on a dry run would).
/// A runner's unit names its runner's row as its fault (triage_route's 4th column): one fault, one
/// row (ar-9770 filed gc's unit beside ar-9771, gc's runner).
pub fn unit_rows(failed: &str, gone: &BTreeSet<&str>) -> String {
    units(failed)
        .filter(|(u, ..)| !gone.contains(u))
        .map(|(u, res, load, trans)| {
            let why = unit_reset_why(u, load, trans).map_or(String::new(), |w| format!(", {w}"));
            let fault = unit_runner(u).map_or(String::new(), |r| format!("\tfix(runner): {r} is"));
            format!("fix(unit): {u} failed\tfix(unit): {u} failed: {res}{why}\t#high{fault}\n")
        })
        .collect()
}

/// triage_reset_gone's units: `<unit> TAB <Result> TAB <why>` for each failed unit with nothing
/// left to fix but its failed state.
pub fn units_gone(failed: &str) -> String {
    units(failed)
        .filter_map(|(u, res, load, trans)| {
            unit_reset_why(u, load, trans).map(|w| format!("{u}\t{res}\t{w}\n"))
        })
        .collect()
}

/// triage_red_rows: a #low check(red) row for each cc:red_now item (one a line, `<kind> <name>`)
/// with no state on this machine, neither a watch's `<name>.state` in `watch_state` nor a runner's
/// `<name>.conf` in `confs`, the name's `_` read as `-`: a red another host watches. Its title
/// carries the day `since` (from [`red_since`]) gives the item, after the key, as a watch row
/// carries its trip's, so a triage drop of one red holds only that red (ar-9641).
pub fn red_rows(
    items: &str,
    watch_state: &Path,
    confs: &Path,
    since: &BTreeMap<String, i64>,
) -> String {
    items
        .lines()
        .filter(|i| !i.is_empty())
        .filter(|i| {
            let n = i.split_once(' ').map_or(*i, |(_, n)| n).replace('_', "-");
            !watch_state.join(format!("{n}.state")).exists()
                && !confs.join(format!("{n}.conf")).exists()
        })
        .map(|i| {
            let day = since
                .get(i)
                .map(|t| format!(" since {}", crate::clock::local_day(*t)))
                .unwrap_or_default();
            format!("check(red): {i} is red\tcheck(red): {i} is red{day}\t#low\n")
        })
        .collect()
}

/// red_since: when each red item started, as the since file keeps it (`<item> TAB <first seen>
/// TAB <gone>` a line, gone 0 while the last pass that read reds listed it, else when one first
/// did not): cc:red_now has no since, and Prometheus keeps two days, less than a triage drop
/// holds. A red keeps its start while each pass lists it, however far apart the passes run, and
/// across a gone spell of at most `gap` seconds (a flap); past that it has cleared, and a red seen
/// again starts `now`. The caller skips a pass whose read failed, so only a read ages an entry.
/// Returns the file's new text and the starts.
pub fn red_since(prior: &str, items: &str, now: i64, gap: i64) -> (String, BTreeMap<String, i64>) {
    let listed: BTreeSet<&str> = items.lines().filter(|i| !i.is_empty()).collect();
    let mut next: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for l in prior.lines() {
        let f = tab_read(l, 3);
        let (Ok(first), Ok(gone)) = (f[1].parse::<i64>(), f[2].parse::<i64>()) else {
            continue;
        };
        let cleared = gone != 0 && now - gone > gap;
        let kept = match (listed.contains(f[0].as_str()), gone) {
            _ if f[0].is_empty() || cleared => continue,
            (true, _) => (first, 0),
            (false, 0) => (first, now),
            (false, g) => (first, g),
        };
        next.insert(f[0].clone(), kept);
    }
    let mut starts = BTreeMap::new();
    for i in listed {
        let first = next.entry(i.to_string()).or_insert((now, 0)).0;
        starts.insert(i.to_string(), first);
    }
    let text = next
        .iter()
        .map(|(i, (f, g))| format!("{i}\t{f}\t{g}\n"))
        .collect();
    (text, starts)
}

/// watch_since: the epoch Sentinel's `<watch>.since` holds, when its first line is all digits;
/// `Ok(None)` when it is not or the file is missing (a watch that never tripped), `Err` when it
/// cannot be read.
pub fn watch_since(watch_state: &Path, watch: &str) -> Result<Option<String>, String> {
    let p = watch_state.join(format!("{watch}.since"));
    let b = match std::fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let first = b.split(|&c| c == b'\n').next().unwrap_or_default();
    Ok((!first.is_empty() && first.iter().all(u8::is_ascii_digit))
        .then(|| String::from_utf8_lossy(first).into_owned()))
}

/// A text cut to at most `n` bytes, as `cut -c1-n` cuts, kept whole at a character's start so the
/// row stays UTF-8.
fn cut(s: &str, n: usize) -> &str {
    let mut end = s.len().min(n);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// log_lines' read of one proof state dir: each run of runs.jsonl finished at or after `since` with
/// a numeric err range (`err[1] >= err[0]`), oldest first, whose `<name>.stderr.log` is readable and
/// still holds the range, as `<name> TAB <err start>`; then for each line of that byte range the
/// case-folded `err_re` matches (`grep -aiE`) outside a board row's key ([`Errs::keeps`]) and the
/// case-folded `info_re` does not (an error-looking line that is info, never a row; empty: none is), tabs and CRs dropped, `<name> TAB
/// <err start> TAB <log_norm> TAB <line>`. A ledger jq could not read gives nothing, as the pipe it
/// fed read none.
pub fn log_lines(sd: &Path, since: i64, err_re: &str, info_re: &str) -> Result<Vec<u8>, String> {
    let ledger = sd.join("runs.jsonl");
    let b = std::fs::read(&ledger).map_err(|e| format!("{}: {e}", ledger.display()))?;
    let errs = Errs {
        re: Ere::icase(err_re),
        key: Ere::new(BOARD_KEY_ERE.trim_start_matches('^')),
        info: (!info_re.is_empty()).then(|| Ere::icase(info_re)),
        norm: Sed::log_norm(),
    };
    let mut out = Vec::new();
    for (name, a_text, b_text) in log_runs(&String::from_utf8_lossy(&b), since) {
        // the bash read each through `[ -ge ]`, which takes a whole number only
        let (Ok(a), Ok(b)) = (a_text.parse::<i64>(), b_text.parse::<i64>()) else {
            continue;
        };
        let Ok(file) = std::fs::File::open(sd.join(format!("{name}.stderr.log"))) else {
            continue;
        };
        if name.is_empty()
            || file
                .metadata()
                .map_or(true, |m| i128::from(m.len()) < i128::from(b))
        {
            continue;
        }
        out.extend_from_slice(format!("{name}\t{a_text}\n").as_bytes());
        if b > a && a >= 0 {
            let lead = format!("{name}\t{a_text}\t");
            run_errors(&mut out, file, a as u64, (b - a) as u64, &lead, &errs);
        }
    }
    Ok(out)
}

/// The jq half of log_lines: `[name, err[0], err[1]]` as `@tsv` writes each, for each run of the
/// ledger finished at or after `since` whose err range is two numbers in order, oldest first. A
/// ledger jq could not read gives none: a text that is no JSON, or a selected run that is no object
/// or whose err is no array (`.err[0]` fails the whole read).
fn log_runs(ledger: &str, since: i64) -> Vec<(String, String, String)> {
    use crate::json::{self, Value};
    let Ok(runs) = json::stream(ledger)
        .map(|r| r.map(|(v, _)| v))
        .collect::<Result<Vec<Value>, _>>()
    else {
        return Vec::new();
    };
    let (zero, from) = (Value::Num(0.0), Value::Num(since as f64));
    let mut kept = Vec::new();
    for r in &runs {
        if json::cmp(r.or("finished", &zero), &from) == std::cmp::Ordering::Less {
            continue;
        }
        let err = r.at("err");
        if !matches!(r, Value::Obj(_) | Value::Null) || !matches!(err, Value::Arr(_) | Value::Null)
        {
            return Vec::new();
        }
        let at = |i: usize| err.items().get(i).and_then(Value::as_f64);
        if matches!((at(0), at(1)), (Some(a), Some(b)) if b >= a) {
            kept.push(r);
        }
    }
    kept.sort_by(|a, b| json::cmp(a.at("finished"), b.at("finished")));
    // jq's @tsv stops the stream at a name it cannot write, keeping the lines before it
    let mut rows = Vec::new();
    for r in kept {
        let err = r.at("err").items();
        let (Ok(name), Ok(a), Ok(b)) = (
            json::tsv_cell(r.at("name")),
            json::tsv_cell(&err[0]),
            json::tsv_cell(&err[1]),
        ) else {
            break;
        };
        rows.push((name, a, b));
    }
    rows
}

/// What log_lines keeps of a run's lines and how it keys them: an error line (`re`) that is no info
/// line (`info`), and its log_norm.
struct Errs {
    re: Ere,
    key: Ere,
    info: Option<Ere>,
    norm: Sed,
}

impl Errs {
    /// A red's key names the red and says nothing of how the line went: `check(alert):
    /// HomelabCronJobFailed x firing: sent to the outbox` filed a red about its own red (ar-11433).
    fn keeps(&self, line: &str) -> bool {
        self.re.is_match(line)
            && self.re.is_match(&self.key.replace(line, "KEY", true))
            && !self.info.as_ref().is_some_and(|i| i.is_match(line))
    }
}

/// The `len` bytes of `file` from `start`, each line `errs` keeps with tabs, CRs and NULs dropped
/// (`tr -d '\t\r'`, and bash's read drops a NUL), as `<lead><log_norm> TAB <line>`.
fn run_errors(
    out: &mut Vec<u8>,
    mut file: std::fs::File,
    start: u64,
    len: u64,
    lead: &str,
    errs: &Errs,
) {
    use std::io::{Read, Seek, SeekFrom};
    let mut range = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.take(len).read_to_end(&mut range).is_err()
    {
        return;
    }
    for line in range.split(|&c| c == b'\n') {
        // grep -a matched a line with a NUL in it, which the C string regexec reads cannot hold
        let text: Vec<u8> = line.iter().copied().filter(|&c| c != 0).collect();
        if line.is_empty() || !errs.keeps(&String::from_utf8_lossy(&text)) {
            continue;
        }
        let line: Vec<u8> = text
            .into_iter()
            .filter(|c| !matches!(c, b'\t' | b'\r'))
            .collect();
        out.extend_from_slice(lead.as_bytes());
        out.extend_from_slice(errs.norm.run(&String::from_utf8_lossy(&line)).as_bytes());
        out.push(b'\t');
        out.extend_from_slice(&line);
        out.push(b'\n');
    }
}

/// What the watch half of triage_rows, watch_keys and watch_tripped_since read beside the routes
/// settings: the store's quarantine dir (empty when it could not be found), the off projects
/// (`None` when dispatch_off_list could not read them), the priority words (priority.sh's
/// PRIO_WORDS, most urgent first), the patience at TRIP (TRIAGE_WATCH_AFTER, and
/// TRIAGE_WATCH_HIGH_AFTER at high) and the alerts the aggregate watch lists (triage_alerts' lines).
pub struct WatchReds {
    pub ctx: Ctx,
    pub quarantine: String,
    pub off: Option<String>,
    pub prio: Vec<String>,
    pub after: i64,
    pub high_after: i64,
    pub alerts: String,
}

impl WatchReds {
    fn manifest(&self, n: &str) -> String {
        format!("{}/{n}.yaml", self.ctx.watches)
    }

    fn state_file(&self, n: &str, ext: &str) -> Option<String> {
        crate::text::cat(format!("{}/{n}.{ext}", self.ctx.state))
    }

    /// watch_rank: a watch level is its own scale on the priority words: the level's rank, low's
    /// for a level that is no word, capped at high (a red is never urgent on its own).
    fn rank(&self, level: &str) -> usize {
        let at = |w: &str| self.prio.iter().position(|p| p == w);
        let high = at("high").unwrap_or(0);
        at(level).or_else(|| at("low")).unwrap_or(0).max(high)
    }

    /// watch_pri: the `#<word>` a red row at that watch level files at.
    fn pri(&self, level: &str) -> String {
        format!(
            "#{}",
            self.prio.get(self.rank(level)).map_or("", String::as_str)
        )
    }

    /// watch_after: seconds a watch of that severity stays at TRIP before it is a red.
    fn patience(&self, severity: &str) -> i64 {
        match self.prio.get(self.rank(severity)).map(String::as_str) {
            Some("high") => self.high_after,
            _ => self.after,
        }
    }

    /// watch_off: the watch's `project:` is one the human turned off; like a paused watch it is no
    /// live red. Off projects that cannot be read are said and read as on, so the red still files.
    fn off(&self, n: &str) -> bool {
        let Some(p) = watch::field(&self.manifest(n), "project").filter(|p| !p.is_empty()) else {
            return false;
        };
        match &self.off {
            Some(list) => format!(" {list} ").contains(&format!(" {p} ")),
            None => {
                eprintln!("fleet-bench: watch {n}: the off projects (#dispatch/off) cannot be read, so it files as on");
                false
            }
        }
    }

    /// watch_tripped_since: when the watch tripped, once it is past triage's patience for its
    /// manifest's severity; never for a paused or an off watch, nor a stale TRIP (this host's Sentinel
    /// stopped polling it: razer-laptop's frozen 11-19 home-k3s-kubeconfig-cert trip filed #high
    /// hc-1376 on 11-30 while the lease holder read OK).
    pub fn tripped_since(&self, n: &str, now: i64) -> Option<String> {
        if watch::paused(&self.ctx.watches, n)
            || self.state_file(n, "state").as_deref() != Some("TRIP")
        {
            return None;
        }
        let lastrun = self.state_file(n, "lastrun").unwrap_or_default();
        if watch::is_stale(&self.manifest(n), &lastrun, now) || self.off(n) {
            return None;
        }
        let since = watch_since(Path::new(&self.ctx.state), n).ok().flatten()?;
        let t: i64 = since.parse().ok()?;
        (now - t >= self.patience(&watch::severity(&self.manifest(n)))).then_some(since)
    }

    /// The aggregate watch's firing alerts, `<name> TAB <id> TAB <firing start>` a line (the start
    /// may be missing).
    fn alert_lines(&self) -> Vec<Vec<String>> {
        self.alerts
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| tab_read(l, 3))
            .collect()
    }

    /// The watch half of triage_rows: key, text and priority (tab-separated) for each watch held at
    /// TRIP past its patience. A quarantine (`UNTIL OWNER AT WHY` in the store) names the red's owner
    /// and files no row until UNTIL, unless the probe names a red it was not taken on: that one is
    /// filed now, as the why (ar-3916). The aggregate Alertmanager watch files a row for each
    /// firing alert it lists instead of its own, so each alert has a cause and an item of its own.
    pub fn rows(&self, now: i64) -> String {
        let mut out = String::new();
        let norm = Sed::log_norm();
        for (_, n) in listed(&self.ctx.state, ".state") {
            let Some(since) = self.tripped_since(&n, now) else {
                continue;
            };
            let Some(unc) = self.uncovered(&n, now) else {
                continue;
            };
            let pri = self.pri(&watch::trip_level(&self.manifest(&n), &self.ctx.state));
            let alerts = if n == self.ctx.alert_watch {
                self.alert_lines()
            } else {
                Vec::new()
            };
            if alerts.is_empty() {
                out.push_str(&self.watch_row(&n, &since, unc, &pri, &norm));
            } else {
                out.push_str(&self.alert_rows(&alerts, &since, &pri));
            }
        }
        out
    }

    /// The first red an open quarantine on `n` does not cover, with the quarantine's owner; `Some(None)`
    /// when no quarantine is open, `None` when one covers every red or a hold blinds the watch's
    /// source (no row: the hold's end moves it, ar-11648).
    fn uncovered(&self, n: &str, now: i64) -> Option<Option<(String, String)>> {
        if watch::held(&self.ctx.state, n) {
            return None;
        }
        if !watch::quarantine_open(&self.quarantine, n, now) {
            return Some(None);
        }
        let first = watch::uncovered(&self.quarantine, &self.ctx.state, n)
            .into_iter()
            .next()?;
        let fields = watch::read_fields(&format!("{}/{n}.quarantine", self.quarantine));
        Some(Some((first, fields.get(1).cloned().unwrap_or_default())))
    }

    /// The aggregate Alertmanager watch's rows, one a firing alert it lists. The title carries the
    /// alert's own firing day after the key (the watch's when the probe gave none), as a watch row
    /// carries its trip's, so a triage drop of one firing holds only that firing (ar-9641).
    fn alert_rows(&self, alerts: &[Vec<String>], since: &str, pri: &str) -> String {
        let (w, day) = (
            &self.ctx.alert_watch,
            crate::clock::local_day(since.parse().unwrap_or(0)),
        );
        alerts
            .iter()
            .map(|f| {
                let (name, id) = (&f[0], &f[1]);
                let fired = f[2].parse().map_or(day.clone(), crate::clock::local_day);
                format!(
                    "check(alert): {name} {id} firing\tcheck(alert): {name} {id} firing since {fired}, {w} tripped since {day}, expected: no fleet=fix alert, evidence: watch-companion-loop list --long {w}\t{pri}\n"
                )
            })
            .collect()
    }

    /// A watch's own row: its title, the healthy state its manifest's `what:` gives, and the why, the
    /// first red line (or the one no quarantine covers), normalized so a new pid or timestamp in it
    /// does not edit the row every pass.
    fn watch_row(
        &self,
        n: &str,
        since: &str,
        unc: Option<(String, String)>,
        pri: &str,
        norm: &Sed,
    ) -> String {
        let red = match &unc {
            Some((l, _)) => l.clone(),
            None => watch::red_lines(&format!("{}/{n}.out", self.ctx.state))
                .into_iter()
                .next()
                .unwrap_or_default(),
        };
        let mut why = cut(&norm.run(&red).replace('#', ""), 100).to_string();
        if let Some((_, owner)) = &unc {
            why.push_str(&format!(" (not covered by the quarantine {owner} holds)"));
        }
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(", why: {why}, evidence: watch-companion-loop list --long {n}")
        };
        let what = Some(what(&self.manifest(n))).filter(|w| !w.is_empty());
        let title = self.ctx.watch_title(n, since);
        format!(
            "{}\t{title}, expected: {}{why}\t{pri}\n",
            watch_key(&title),
            what.as_deref().unwrap_or("no manifest")
        )
    }

    /// watch_keys: the row key of every watch in `state` (watch_title, its trip day from `.since`, else
    /// 1970-01-01), less a paused or off one, and at TRIP less the aggregate alert watch while it lists
    /// alerts (its alerts are its rows).
    pub fn keys(&self, state: &str) -> String {
        let mut out = String::new();
        for (path, n) in listed(&self.ctx.state, ".state") {
            if crate::text::cat(&path).as_deref() != Some(state)
                || watch::paused(&self.ctx.watches, &n)
                || self.off(&n)
            {
                continue;
            }
            if state == "TRIP" && n == self.ctx.alert_watch && !self.alert_lines().is_empty() {
                continue;
            }
            let since = watch_since(Path::new(&self.ctx.state), &n)
                .ok()
                .flatten()
                .unwrap_or_else(|| "0".into());
            out.push_str(&watch_key(&self.ctx.watch_title(&n, &since)));
            out.push('\n');
        }
        out
    }
}

/// A manifest's `what:`, one line or a folded block, its first sentence (the healthy state), cut to
/// 100 bytes; empty for none.
fn what(manifest: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let lines = lines_of(manifest);
    let mut on = false;
    for l in &lines {
        if let Some(rest) = l.strip_prefix("what:") {
            let rest = rest.trim_start_matches(is_space);
            let rest = rest
                .strip_prefix('>')
                .or_else(|| rest.strip_prefix('|'))
                .map_or(rest, |r| r.strip_prefix('-').unwrap_or(r));
            let rest = rest.trim_start_matches(is_space);
            on = true;
            if !rest.is_empty() {
                parts.push(rest);
            }
        } else if on && l.starts_with(is_space) {
            parts.push(l.trim_start_matches(is_space));
        } else if on {
            break;
        }
    }
    let mut text: String = parts.iter().map(|p| format!("{p} ")).collect();
    if let Some(i) = text.find(". ") {
        text.truncate(i + 1);
    }
    cut(text.trim_end_matches(is_space), 100).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    #[test]
    fn log_sig_is_the_head_of_sha1sum_of_runner_tab_line() {
        // printf 'alpha\t%s' 'error: seen once' | sha1sum | cut -c1-8
        assert_eq!(log_sig(b"alpha", b"error: seen once"), "99fc44ad");
    }

    /// log_lines' output: each run `(name, start, error lines)` in the order given.
    fn lines(runs: &[(&str, u32, &[&str])]) -> Vec<u8> {
        let mut out = String::new();
        for (name, start, errs) in runs {
            out.push_str(&format!("{name}\t{start}\n"));
            for e in *errs {
                out.push_str(&format!("{name}\t{start}\t{}\t{e}\n", e.to_lowercase()));
            }
        }
        out.into_bytes()
    }

    fn text(rows: Vec<u8>) -> String {
        String::from_utf8(rows).unwrap()
    }

    #[test]
    fn a_signature_in_recur_runs_one_of_them_newest_is_a_row() {
        let l = lines(&[
            ("alpha", 0, &["error: A"]),
            ("alpha", 10, &["error: A", "error: B"]),
            ("alpha", 20, &[]),
            ("beta", 0, &["fatal: C"]),
        ]);
        let logs = logs(&l, 2);
        let a = log_sig(b"alpha", b"error: a");
        // A is in two runs and in the newest two; B once; C once in beta's one run
        assert_eq!(
            text(logs.rows(2, |_| Vec::new())),
            format!("fix(logs): alpha error {a}:\tfix(logs): alpha error {a}: error: A\t#low\n")
        );
        let b = log_sig(b"alpha", b"error: b");
        let c = log_sig(b"beta", b"fatal: c");
        let mut want = [
            format!("fix(logs): alpha error {a}:\n"),
            format!("fix(logs): alpha error {b}:\n"),
            format!("fix(logs): beta error {c}:\n"),
            "runner alpha\n".into(),
        ];
        want.sort();
        assert_eq!(text(logs.recent(2)), want.concat());
    }

    #[test]
    fn a_signature_none_of_the_newest_runs_logged_is_no_row_and_not_recent() {
        let l = lines(&[
            ("alpha", 0, &["error: A"]),
            ("alpha", 10, &["error: A"]),
            ("alpha", 20, &[]),
            ("alpha", 30, &[]),
        ]);
        let logs = logs(&l, 2);
        assert!(logs.rows(2, |_| Vec::new()).is_empty());
        assert_eq!(text(logs.recent(2)), "runner alpha\n");
    }

    #[test]
    fn a_run_counts_once_and_twice_recur_runs_is_high() {
        let l = lines(&[
            ("a", 0, &["error: x", "error: x"]),
            ("a", 1, &["error: x"]),
            ("a", 2, &["error: x"]),
            ("a", 3, &["error: x"]),
        ]);
        let rows = text(logs(&l, 2).rows(2, |_| Vec::new()));
        assert!(rows.ends_with(": error: x\t#high\n"), "{rows}");
        let once = lines(&[("a", 0, &["error: x"]), ("a", 1, &[])]);
        assert!(logs(&once, 2).rows(2, |_| Vec::new()).is_empty());
    }

    #[test]
    fn a_log_line_naming_its_runners_failure_why_names_the_runner_row_as_its_fault() {
        let sd = Scratch::new("fold");
        let norm = Sed::log_norm();
        // the newest FAILED or STALLED line, whatever the verdict now: gc has since WORKED
        write(
            &sd.0.join("gc/activity.log"),
            "[2026-12-14T20:00:00-08:00] outcome=FAILED why: old\n\
             [2026-12-14T20:24:01-08:00] outcome=FAILED log-rotate WORKED; worktree-gc FAILED: \
             why: could not start queue item have-bee-gone-for-snoopy-dewdrop-p8 (exit 1): \
             worktree: no free slot | ok\n\
             [2026-12-14T21:00:00-08:00] outcome=WORKED\n",
        );
        let why = runner_why(&sd.0, b"gc", &norm);
        // split at ` | `, normalized and lowercased as `lines` hands a log line, and `ok` too short
        assert_eq!(
            why,
            [b"could not start queue item s (exit n): worktree: no free slot".to_vec()]
        );
        assert!(runner_why(&sd.0, b"none", &norm).is_empty());
        // log_lines hands the line log_norm'd, as `lines` hands it lowercased
        let line = norm.run("Error: could not start queue item ar-9015-the-next-one (exit 1): worktree: no free slot");
        let (line, other) = (line.as_str(), "error: lock held by another pass");
        let l = lines(&[("gc", 0, &[line, other]), ("gc", 10, &[line, other])]);
        let rows = text(logs(&l, 2).rows(2, |r| runner_why(&sd.0, r, &norm)));
        let mut rows = rows.lines();
        let (a, b) = (rows.next().unwrap(), rows.next().unwrap());
        let (fold, alone) = if a.contains("free slot") {
            (a, b)
        } else {
            (b, a)
        };
        assert!(fold.ends_with("\t#low\tfix(runner): gc is"), "{fold}");
        assert!(alone.ends_with("\t#low"), "{alone}");
    }

    #[test]
    fn the_sample_drops_its_stamp_reads_a_hash_as_no_and_is_cut_at_80_bytes() {
        assert_eq!(
            sample(b"[12:00:01]  error: issue #4 failed"),
            b"error: issue no.4 failed"
        );
        assert_eq!(sample(b"[no close error"), b"[no close error");
        let long = [b'x'; 100];
        assert_eq!(sample(&long).len(), 80);
        // cut -c cuts bytes, so a two-byte character at the edge is split as it was
        let mut wide = vec![b'x'; 79];
        wide.extend_from_slice("e\u{301}".as_bytes());
        wide.extend_from_slice("\u{e9}".as_bytes());
        assert_eq!(sample(&wide), [&[b'x'; 79][..], b"e"].concat());
    }

    #[test]
    fn the_runners_and_keys_are_lowercased_as_board_keys_are() {
        let l = lines(&[("Delta", 0, &["Error: X"]), ("Delta", 5, &["Error: X"])]);
        let sig = log_sig(b"Delta", b"error: x");
        assert_eq!(
            text(logs(&l, 2).recent(2)),
            format!("fix(logs): delta error {sig}:\nrunner delta\n")
        );
    }

    #[test]
    fn a_unit_row_names_its_result_and_reset_why_less_the_gone_ones() {
        let failed = "foo.service\texit-code\tloaded\tno\n\
                      gone.service\texit-code\tnot-found\tno\n\
                      run-u7.service\t\tloaded\tyes\n\
                      run-p1.scope\tresources\tloaded\tyes\n";
        let gone: BTreeSet<&str> = ["gone.service"].into();
        assert_eq!(
            unit_rows(failed, &gone),
            "fix(unit): foo.service failed\tfix(unit): foo.service failed: exit-code\t#high\n\
             fix(unit): run-u7.service failed\tfix(unit): run-u7.service failed: unknown, a hand systemd-run with no --collect\t#high\n\
             fix(unit): run-p1.scope failed\tfix(unit): run-p1.scope failed: resources\t#high\n"
        );
        assert_eq!(
            units_gone(failed),
            "gone.service\texit-code\tthe unit file is gone\n\
             run-u7.service\tunknown\ta hand systemd-run with no --collect\n"
        );
        assert_eq!(unit_reset_why("x.scope", "loaded", "yes"), None);
        let runners = "agentctl@gc.service\texit-code\tloaded\tno\n\
                       agentctl-missed@gc.service\texit-code\tloaded\tno\n\
                       agentctl@.service\texit-code\tloaded\tno\n";
        assert_eq!(
            unit_rows(runners, &BTreeSet::new()),
            "fix(unit): agentctl@gc.service failed\tfix(unit): agentctl@gc.service failed: exit-code\t#high\tfix(runner): gc is\n\
             fix(unit): agentctl-missed@gc.service failed\tfix(unit): agentctl-missed@gc.service failed: exit-code\t#high\tfix(runner): gc is\n\
             fix(unit): agentctl@.service failed\tfix(unit): agentctl@.service failed: exit-code\t#high\n",
            "a runner's unit names its runner's row as its fault"
        );
    }

    #[test]
    fn a_red_item_with_local_state_files_no_row() {
        let d = Scratch::new("triage-red-rows");
        let (state, confs) = (d.0.join("state"), d.0.join("agents"));
        write(&state.join("voice-puck.state"), "TRIP");
        write(&confs.join("dream.conf"), "NAME=dream");
        let items = "watch voice_puck\nrunner dream\nwatch kitchen_puck\n\nlone\n";
        let since = BTreeMap::from([("lone".to_string(), 1_000_000)]);
        let day = crate::clock::local_day(1_000_000);
        assert_eq!(
            red_rows(items, &state, &confs, &since),
            format!(
                "check(red): watch kitchen_puck is red\tcheck(red): watch kitchen_puck is red\t#low\n\
                 check(red): lone is red\tcheck(red): lone is red since {day}\t#low\n"
            )
        );
    }

    #[test]
    fn a_red_keeps_its_start_while_listed_and_starts_anew_once_gone_past_the_gap() {
        let (gap, t0) = (3600, 1_000_000);
        let (file, starts) = red_since("", "watch a\n\nnode b NotReady\n", t0, gap);
        assert_eq!(starts["watch a"], t0);
        assert_eq!(
            file,
            format!("node b NotReady\t{t0}\t0\nwatch a\t{t0}\t0\n")
        );
        // no pass for twice the gap (dispatch held): a red still listed keeps its start
        let t1 = t0 + 2 * gap;
        let (file, starts) = red_since(&file, "watch a\nnode b NotReady\n", t1, gap);
        assert_eq!(starts["watch a"], t0);
        // a pass without b marks it gone; back inside the gap (a flap) it keeps its start
        let (file, _) = red_since(&file, "watch a\n", t1 + 60, gap);
        assert!(file.contains(&format!("node b NotReady\t{t0}\t{}\n", t1 + 60)));
        let (file, starts) = red_since(&file, "node b NotReady\n", t1 + 120, gap);
        assert_eq!(starts["node b NotReady"], t0);
        // a gone past the gap has cleared, so a red seen again is a new start
        let t3 = t1 + 120 + gap + 1;
        let (file, starts) = red_since(&file, "watch a\n", t3, gap);
        assert_eq!(starts["watch a"], t3);
        assert_eq!(
            file,
            format!("node b NotReady\t{t0}\t{t3}\nwatch a\t{t3}\t0\n")
        );
        // a torn or foreign line is skipped
        assert_eq!(red_since("junk\nx\ty\tz\n", "", t3, gap).0, "");
    }

    #[test]
    fn watch_since_reads_a_first_line_of_digits_only() {
        let d = Scratch::new("triage-watch-since");
        for (n, body) in [
            ("a", "1796741527\n"),
            ("b", "12 \n"),
            ("c", ""),
            ("e", "17\nx"),
        ] {
            write(&d.0.join(format!("{n}.since")), body);
        }
        assert_eq!(watch_since(&d.0, "a"), Ok(Some("1796741527".into())));
        assert_eq!(watch_since(&d.0, "b"), Ok(None));
        assert_eq!(watch_since(&d.0, "c"), Ok(None));
        assert_eq!(watch_since(&d.0, "e"), Ok(Some("17".into())));
        assert_eq!(watch_since(&d.0, "none"), Ok(None));
        std::fs::create_dir(d.0.join("dir.since")).unwrap();
        assert!(watch_since(&d.0, "dir").is_err());
    }

    #[test]
    fn verdict_at_reads_a_runner_rows_verdict_and_a_log_rows_newest_error_run() {
        let s = Scratch::new("triage-verdict-at");
        let key = String::from_utf8(row_key(b"a", b"error: lock held")).unwrap();
        // run 80 logged the error; the empty run at 40 and the clean one at 120 did not
        let text = "a\t0\na\t0\terror: lock held\terror: lock /x held\n\
                    a\t40\na\t40\n\
                    a\t80\na\t80\terror: lock held\terror: lock /y held\n\
                    b\t5\nb\t5\terror: lock held\terror: lock /z held\n\
                    a\t120\na\t120\tother\tother\n";
        write(
            &s.0.join("runs.jsonl"),
            "{\"name\":\"a\",\"finished\":1000,\"err\":[0,40]}\n\
             {\"name\":\"a\",\"finished\":1100,\"err\":[40,40]}\n\
             {\"name\":\"a\",\"finished\":1200,\"err\":[80,80]}\n\
             {\"name\":\"a\",\"finished\":1300,\"err\":[80,120]}\n\
             {\"name\":\"b\",\"finished\":1250,\"err\":[5,9]}\n\
             {\"name\":\"a\",\"finished\":1400,\"err\":[120,160]}\n",
        );
        let v =
            |k: &str| String::from_utf8(verdict_at(&s.0, k.as_bytes(), text.as_bytes())).unwrap();
        assert_eq!(
            v(&key),
            "1300\n",
            "the non-empty run at 80, not the empty one before it"
        );
        assert_eq!(v(&key.to_ascii_uppercase()), "1300\n", "any case");
        // NEGATIVE CONTROLS: another runner's line with the same text is its own; an unseen signature,
        // another row kind and an unread runner verdict give nothing
        let b = String::from_utf8(row_key(b"b", b"error: lock held")).unwrap();
        assert_eq!(v(&b), "1250\n");
        assert_eq!(v("fix(logs): a error 00000000:"), "");
        assert_eq!(v("check(watch): a tripped"), "");
        assert_eq!(v("fix(runner): a is STALLED"), "");
        std::fs::create_dir(s.0.join("a")).unwrap();
        write(&s.0.join("a").join("last-outcome"), "STALLED");
        let f = std::fs::File::options()
            .write(true)
            .open(s.0.join("a").join("last-outcome"))
            .unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_797_000_000))
            .unwrap();
        assert_eq!(v("fix(runner): a is STALLED"), "1797000000\n");
    }

    #[test]
    fn log_lines_reads_each_run_range_oldest_first_and_its_error_lines() {
        let s = Scratch::new("triage-log-lines");
        let log = "boot ok\nERROR: open \"/tmp/a b\" failed 12 times\nfine\n[12:00] error at deadbeef12\n";
        write(&s.0.join("a.stderr.log"), log);
        write(&s.0.join("b.stderr.log"), "short\n");
        write(&s.0.join("c.stderr.log"), "old error\n");
        let n = log.len();
        write(
            &s.0.join("runs.jsonl"),
            &format!(
                "{{\"name\":\"b\",\"finished\":300,\"err\":[0,99]}}\n\
                 {{\"name\":\"a\",\"finished\":200,\"err\":[0,{n}]}}\n\
                 {{\"name\":\"c\",\"finished\":50,\"err\":[0,9]}}\n\
                 {{\"name\":\"a\",\"finished\":250,\"err\":[8,8]}}\n\
                 {{\"name\":\"a\",\"finished\":260,\"err\":[9,3]}}\n"
            ),
        );
        let out = String::from_utf8(log_lines(&s.0, 100, "error|fail", "").unwrap()).unwrap();
        assert_eq!(
            out,
            "a\t0\n\
             a\t0\tERROR: open \"Q\" failed N times\tERROR: open \"/tmp/a b\" failed 12 times\n\
             a\t0\terror at H\t[12:00] error at deadbeef12\n\
             a\t8\n",
            "the old run, the reversed range and the range past its log's end are no run"
        );
        write(
            &s.0.join("runs.jsonl"),
            "{\"name\":\"a\",\"finished\":200,\"err\":{}}\n",
        );
        assert_eq!(
            log_lines(&s.0, 100, "error", "").unwrap(),
            b"",
            "jq failed on .err[0] of an object"
        );
        write(&s.0.join("d.stderr.log"), "disk\0 fail\0ed\n");
        write(
            &s.0.join("runs.jsonl"),
            "{\"name\":\"d\",\"finished\":200,\"err\":[0,14]}\n",
        );
        assert_eq!(
            log_lines(&s.0, 100, "failed", "").unwrap(),
            b"d\t0\nd\t0\tdisk failed\tdisk failed\n",
            "grep -a matches a line with a NUL; read drops the NUL"
        );
        write(&s.0.join("runs.jsonl"), "not json\n");
        assert_eq!(log_lines(&s.0, 100, "error", "").unwrap(), b"");
        assert!(log_lines(&s.0.join("none"), 100, "error", "").is_err());
    }

    #[test]
    fn two_runs_failing_to_start_different_items_are_one_row_and_info_lines_none() {
        let s = Scratch::new("triage-log-slugs");
        let run = |slug: &str| {
            format!(
                "fleet-dispatch: could not start queue item {slug} (exit 1): wt new failed\n\
                 fleet-dispatch: started 2 queue item(s), then one launch failed: could not start queue item {slug} (exit 1)\n\
                 inbox-triage: agent-runtime: left in place, the board's intake refused it: #from/fleet-bench fix(logs): x error 1a2b3c4d:\n\
                 HEAD is now at 1a2b3c4 fix(x): a failed run retries\n"
            )
        };
        let refused = "inbox-triage: agent-runtime: left in place, the board's intake refused it: #from/ar-9180 fix(x): build failed\n";
        let (one, two) = (
            run("pelsa-lok-at-the-abundant-karp-p2"),
            run("ar-9180") + refused,
        );
        write(&s.0.join("d.stderr.log"), &format!("{one}{two}"));
        let (n, m) = (one.len(), one.len() + two.len());
        write(
            &s.0.join("runs.jsonl"),
            &format!(
                "{{\"name\":\"d\",\"finished\":200,\"err\":[0,{n}]}}\n\
                 {{\"name\":\"d\",\"finished\":300,\"err\":[{n},{m}]}}\n"
            ),
        );
        // an info ERE of this test's own; fleet_bench_triage_rows.bats drives fleet-bench's default
        let info = "started [0-9]+ queue item|#from/fleet-bench |^HEAD is now at ";
        let out = log_lines(&s.0, 100, "error|fatal|traceback|failed", info).unwrap();
        let sig = log_sig(
            b"d",
            b"fleet-dispatch: could not start queue item S (exit N): wt new failed",
        );
        let first = &one[..80];
        let kept = String::from_utf8_lossy(&out);
        assert!(
            kept.contains("#from/ar-9180 fix(x): build failed"),
            "an intake refusal of another row is kept: {kept}"
        );
        assert_eq!(
            text(logs(&out, 2).rows(2, |_| Vec::new())),
            format!("fix(logs): d error {sig}:\tfix(logs): d error {sig}: {first}\t#low\n"),
            "one signature for both slugs; the start count, the echoed fleet-bench row and git's reset line file nothing"
        );
    }

    /// ar-11433: 2768cdf9 was "sent to the outbox" about a red whose alert is named ...Failed.
    #[test]
    fn an_error_word_in_a_board_key_alone_is_no_error() {
        let s = Scratch::new("triage-log-keys");
        let failed = "fleet-dispatch: triage: board write failed for check(alert): HomelabCronJobFailed convergence-check firing\n";
        let log = [
            "fleet-dispatch: triage: check(alert): HomelabCronJobFailed convergence-check firing: sent to the outbox\n",
            "fleet-dispatch: triage: check(watch): gateway-errors tripped since 2026-12-20: already filed\n",
            "fleet-dispatch: could not queue fix(logs): alpha error 1a2b3c4d: waits on after gm-1 (open)\n",
            failed,
        ]
        .concat();
        write(&s.0.join("d.stderr.log"), &log);
        write(
            &s.0.join("runs.jsonl"),
            &format!(
                "{{\"name\":\"d\",\"finished\":200,\"err\":[0,{}]}}\n",
                log.len()
            ),
        );
        let out = log_lines(&s.0, 100, "error|fatal|traceback|failed", "").unwrap();
        let out = String::from_utf8(out).unwrap();
        let kept: Vec<&str> = out
            .lines()
            .filter_map(|l| l.splitn(4, '\t').nth(3))
            .collect();
        assert_eq!(kept, [failed.trim_end()]);
    }

    fn reds(s: &Scratch) -> WatchReds {
        let d = s.0.display().to_string();
        WatchReds {
            ctx: Ctx::new(
                &format!("{d}/routes"),
                &format!("{d}/watches"),
                &format!("{d}/state"),
                &format!("{d}/skills"),
                6,
                "alertmanager-fleet",
                "no-such-notes-command",
                r"^check\(watch\): ([A-Za-z0-9._-]+)",
                r"^check\([a-z0-9-]+\)$",
            ),
            quarantine: format!("{d}/quarantine"),
            off: Some("game".into()),
            prio: ["urgent", "high", "normal", "low"]
                .map(String::from)
                .to_vec(),
            after: 3600,
            high_after: 600,
            alerts: String::new(),
        }
    }

    fn tripped(s: &Scratch, n: &str, since: i64, manifest: &str, out: &str) {
        write(&s.0.join(format!("watches/{n}.yaml")), manifest);
        write(&s.0.join(format!("state/{n}.state")), "TRIP\n");
        write(&s.0.join(format!("state/{n}.since")), &format!("{since}\n"));
        // polled a second before the tests' now: fresh
        write(&s.0.join(format!("state/{n}.lastrun")), "999999\n");
        write(&s.0.join(format!("state/{n}.out")), out);
    }

    #[test]
    fn a_watch_level_ranks_on_the_priority_words_capped_at_high() {
        let s = Scratch::new("triage-watch-rank");
        let r = reds(&s);
        assert_eq!(r.pri("urgent"), "#high");
        assert_eq!(r.pri("normal"), "#normal");
        assert_eq!(r.pri("nonsense"), "#low");
        assert_eq!(
            (r.patience("high"), r.patience("urgent"), r.patience("low")),
            (600, 600, 3600)
        );
    }

    #[test]
    fn a_watch_past_its_patience_files_a_row_with_its_what_and_why() {
        let s = Scratch::new("triage-watch-rows");
        let now = 1_000_000;
        let disk = "what: >-\n  The disk has room. It is\n  checked hourly.\nseverity: high # paged\ninterval: 5m\n";
        tripped(
            &s,
            "disk",
            now - 700,
            disk,
            "noise\nRED disk 91% full at /var/lib\n",
        );
        tripped(&s, "young", now - 700, "what: fine\n", "boom\n");
        tripped(
            &s,
            "away",
            now - 7200,
            "what: fine\nproject: game\n",
            "boom\n",
        );
        tripped(&s, "nap", now - 7200, "what: fine\n", "boom\n");
        write(&s.0.join("watches/nap.yaml.paused"), "");
        tripped(&s, "bare", now - 7200, "severity: urgent\n", "\n");
        write(&s.0.join("state/bare.level"), "low\n");
        let r = reds(&s);
        let title = |n: &str, t: i64| {
            format!(
                "check(watch): {n} tripped since {}",
                crate::clock::local_day(t)
            )
        };
        let (dt, bt) = (title("disk", now - 700), title("bare", now - 7200));
        assert_eq!(
            r.rows(now),
            format!(
                "{}\t{bt}, expected: no manifest\t#low\n\
                 {}\t{dt}, expected: The disk has room., why: RED disk N% full at P, evidence: watch-companion-loop list --long disk\t#high\n",
                watch_key(&bt),
                watch_key(&dt),
            ),
            "young waits out normal's patience, away's project is off, nap is paused; bare's trip level sets its priority, its severity its patience"
        );
        assert_eq!(r.tripped_since("disk", now), Some((now - 700).to_string()));
        write(
            &s.0.join("state/disk.lastrun"),
            &format!("{}\n", now - 3 * 300 - 1),
        );
        assert_eq!(r.tripped_since("disk", now), None, "a stale TRIP is no red");
        assert_eq!(
            r.keys("TRIP"),
            format!(
                "{}\n{}\n{}\n",
                watch_key(&bt),
                watch_key(&dt),
                watch_key(&title("young", now - 700))
            ),
            "keys take every TRIP whatever its age, less a paused or off one"
        );
    }

    #[test]
    fn a_quarantine_holds_the_row_until_it_names_an_uncovered_red() {
        let s = Scratch::new("triage-watch-quarantine");
        let now = 1_000_000;
        tripped(
            &s,
            "w",
            now - 7200,
            "what: up\n",
            "RED a down\nRED b down\n",
        );
        write(
            &s.0.join("quarantine/w.quarantine"),
            &format!("{} kim {} because\n", now + 60, now - 60),
        );
        write(
            &s.0.join("quarantine/w.quarantine.covers"),
            "RED a down\nRED b down\n",
        );
        let r = reds(&s);
        assert_eq!(r.rows(now), "");
        write(&s.0.join("state/w.out"), "RED a down\nRED c 5 down\n");
        let t = format!(
            "check(watch): w tripped since {}",
            crate::clock::local_day(now - 7200)
        );
        assert_eq!(
            r.rows(now),
            format!(
                "{}\t{t}, expected: up, why: RED c N down (not covered by the quarantine kim holds), evidence: watch-companion-loop list --long w\t#normal\n",
                watch_key(&t)
            )
        );
    }

    #[test]
    fn the_alert_watch_files_a_row_for_each_alert_it_lists() {
        let s = Scratch::new("triage-watch-alerts");
        let now = 1_000_000;
        tripped(
            &s,
            "alertmanager-fleet",
            now - 7200,
            "what: quiet\n",
            "RED x\n",
        );
        let mut r = reds(&s);
        // DiskFull's probe gave its firing start; NodeDown's gave none, so it reads the watch's
        r.alerts = format!(
            "DiskFull\thost-a\t{}\nNodeDown\thost-b\t\n",
            now - 3 * 86400
        );
        let day = crate::clock::local_day(now - 7200);
        let row = |a: &str, id: &str, fired: &str| {
            format!("check(alert): {a} {id} firing\tcheck(alert): {a} {id} firing since {fired}, alertmanager-fleet tripped since {day}, expected: no fleet=fix alert, evidence: watch-companion-loop list --long alertmanager-fleet\t#normal\n")
        };
        assert_eq!(
            r.rows(now),
            row(
                "DiskFull",
                "host-a",
                &crate::clock::local_day(now - 3 * 86400)
            ) + &row("NodeDown", "host-b", &day)
        );
        assert_eq!(r.keys("TRIP"), "", "its alerts are its rows");
        r.alerts = String::new();
        assert!(r.rows(now).contains("expected: quiet, why: RED x"));
        assert_eq!(r.keys("TRIP").lines().count(), 1);
    }

    #[test]
    fn an_alert_row_files_at_the_trips_level_and_a_word_that_is_no_level_leaves_the_manifests() {
        let s = Scratch::new("triage-alert-level");
        let now = 1_000_000;
        tripped(
            &s,
            "alertmanager-fleet",
            now - 7200,
            "what: quiet\nseverity: high\n",
            "RED x\n",
        );
        let mut r = reds(&s);
        r.alerts = "ConvergenceDrift\tdeskslim-1\t\n".into();
        write(&s.0.join("state/alertmanager-fleet.level"), "normal\n");
        let rows = r.rows(now);
        assert!(
            rows.starts_with("check(alert): ConvergenceDrift deskslim-1 firing\t"),
            "{rows}"
        );
        assert!(
            rows.ends_with("\t#normal\n"),
            "the trip's level, not the manifest's high: {rows}"
        );
        write(&s.0.join("state/alertmanager-fleet.level"), "bogus\n");
        assert!(
            r.rows(now).ends_with("\t#high\n"),
            "a word outside the four is no level"
        );
    }

    #[test]
    fn a_trips_level_sets_the_rows_priority_and_its_manifests_severity_the_patience() {
        let s = Scratch::new("triage-watch-severity");
        let now = 1_000_000;
        // a quoted or commented severity reads as its word; medium is none, so normal
        tripped(&s, "quoted", now - 1000, "severity: \"high\"\n", "boom\n");
        tripped(
            &s,
            "commented",
            now - 1000,
            "severity: 'urgent' # page on-call\n",
            "boom\n",
        );
        tripped(
            &s,
            "med-early",
            now - 1000,
            "severity: medium # normal\n",
            "boom\n",
        );
        tripped(
            &s,
            "med-late",
            now - 4000,
            "severity: medium # normal\n",
            "boom\n",
        );
        // past the patience of a high watch, short of a normal one's
        tripped(&s, "paged", now - 1200, "severity: high\n", "boom\n");
        write(&s.0.join("state/paged.level"), "low\n");
        tripped(&s, "quiet", now - 1200, "severity: normal\n", "boom\n");
        write(&s.0.join("state/quiet.level"), "high\n");
        tripped(&s, "loud", now - 1200, "severity: high\n", "boom\n");
        write(&s.0.join("state/loud.level"), "loud\n");
        let rows = reds(&s).rows(now);
        let pri = |n: &str| {
            rows.lines()
                .find(|l| l.starts_with(&format!("check(watch): {n} tripped since\t")))
                .and_then(|l| l.rsplit('\t').next())
                .map(str::to_string)
        };
        assert_eq!(pri("quoted").as_deref(), Some("#high"));
        assert_eq!(pri("commented").as_deref(), Some("#high"));
        assert_eq!(pri("med-early"), None, "normal's patience is not out");
        assert_eq!(pri("med-late").as_deref(), Some("#normal"));
        assert_eq!(pri("paged").as_deref(), Some("#low"));
        assert_eq!(
            pri("quiet"),
            None,
            "a high level does not shorten a normal watch's patience"
        );
        assert_eq!(
            pri("loud").as_deref(),
            Some("#high"),
            "no level word: the manifest's"
        );
    }

    #[test]
    fn a_watch_rows_why_is_its_first_red_line_normalized_so_a_new_pid_leaves_the_row_as_it_was() {
        let s = Scratch::new("triage-watch-why");
        let now = 1_000_000;
        tripped(
            &s,
            "nightly",
            now - 700,
            "what: nightly is healthy.\nseverity: high\n",
            "TRIP exit 1 (want 0)\nnoise\n\n[2026-10-30T03:00:00] pod web-1234 failed #7 at /var/run/x\n",
        );
        let r = reds(&s);
        let first = r.rows(now);
        assert!(
            first.contains(
                ", why: pod S failed N at P, evidence: watch-companion-loop list --long nightly\t"
            ),
            "{first}"
        );
        write(
            &s.0.join("state/nightly.out"),
            "TRIP exit 1 (want 0)\nnoise\n\n[2026-10-30T03:00:00] pod web-5678 failed #9 at /var/run/x\n",
        );
        assert_eq!(r.rows(now), first);
        // a probe of one OK or RED line a stage names its first RED line, not its last OK one
        write(
            &s.0.join("state/nightly.out"),
            "TRIP exit 1 (want 0)\nOK  release.yml: success on main\nRED steam.yml: failure on main\nRED ios-release.yml: failure on main\nOK  Multi (all) of a tag: no run in 72 h\n",
        );
        let staged = r.rows(now);
        assert!(
            staged.contains(", why: RED steam.yml: failure on main, evidence:"),
            "{staged}"
        );
    }

    #[test]
    fn a_quarantine_covers_only_the_reds_it_was_taken_on_and_ends_at_its_until() {
        let s = Scratch::new("triage-watch-covers");
        let now = 1_000_000;
        tripped(&s, "spend", now - 7200, "what: spend is healthy.\n", "");
        let r = reds(&s);
        let quarantine = |until: i64| {
            write(
                &s.0.join("quarantine/spend.quarantine"),
                &format!("{until} ar-1 {} waits on the provider\n", now - 60),
            )
        };
        let covers = |text: &str| write(&s.0.join("quarantine/spend.quarantine.covers"), text);
        let out = |text: &str| write(&s.0.join("state/spend.out"), text);
        quarantine(now + 3600);
        covers("TRIP exit 1\nRED lazer over budget at 2026-11-20T10:00 (91%)\n");
        // the same red at a new time and share is covered
        out("TRIP exit 1\nRED lazer over budget at 2026-11-21T08:13 (97%)\n");
        assert_eq!(r.rows(now), "");
        // a red it was not taken on is one row, its why that red and the owner
        out("TRIP exit 1\nRED main over budget at 2026-11-21T08:13 (99%)\nRED lazer over budget at 2026-11-21T08:13 (97%)\n");
        let rows = r.rows(now);
        assert!(
            rows.contains(", why: RED main over budget at N-N-NTN:N (N%) (not covered by the quarantine ar-1 holds), evidence:"),
            "{rows}"
        );
        assert_eq!(rows.lines().count(), 1);
        // taken on both, the pair reordered with new times and shares: covered
        covers("RED main over budget at 2026-11-20T10:00 (90%)\nRED lazer over budget at 2026-11-20T10:00 (91%)\n");
        out("RED lazer over budget at 2026-11-22T01:02 (98%)\nRED main over budget at 2026-11-22T01:02 (99%)\n");
        assert_eq!(r.rows(now), "");
        // the same shape on another unit is another red
        covers("RED unit a.service failed\n");
        out("RED unit b.service failed\n");
        let rows = r.rows(now);
        assert!(
            rows.contains(", why: RED unit b.service failed (not covered by the quarantine ar-1 holds), evidence:"),
            "{rows}"
        );
        // covers that name no red, or no covers file, cover whatever is red
        covers("");
        assert_eq!(r.rows(now), "");
        std::fs::remove_file(s.0.join("quarantine/spend.quarantine.covers")).unwrap();
        assert_eq!(r.rows(now), "");
        // past its UNTIL the red files as any other
        quarantine(now - 1);
        let rows = r.rows(now);
        assert!(
            rows.contains(", why: RED unit b.service failed, evidence:"),
            "{rows}"
        );
    }
}
