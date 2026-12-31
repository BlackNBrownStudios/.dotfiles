//! `agentctl report`: the runner status contract and the run envelope agentctl@.service wires into
//! every runner (`--lifecycle start` in ExecStartPost, `stop` in ExecStopPost, `missed` in the
//! OnFailure= handler agentctl-missed@.service).
//!
//! systemd tells a reader whether a unit runs; it cannot tell it what the runner is working on. The
//! one shape every runner publishes is `<state>/<name>/status`, key=value one per line, replaced
//! atomically: `state` (working|idle|ok|blocked|error), `project`, `item`, `detail`, `next` (epoch of
//! the runner's own next try, for one no timer starts) and `updated`. Readers parse the file, not
//! this verb. Writes merge, so `report item=...` never wipes `project`, and an unknown key is refused
//! rather than stored where nobody reads it.
//!
//! The envelope also keeps the proof contract's engine half (a run that starts is PENDING; one that
//! exits still PENDING is STALLED, or FAILED when a kill gave it no chance), and the run ledger,
//! `<state>/runs.jsonl`, one line per finished run with its byte range in the shared logs.

use super::{liveness, read_trim, Env};
use fleet_store::proof;
use std::fs::{self, File, OpenOptions};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const KEYS: [&str; 6] = ["state", "project", "item", "detail", "next", "updated"];
const STATES: [&str; 5] = ["working", "idle", "ok", "blocked", "error"];
/// How long a start or missed report waits for the run lock before it goes on unlocked: start runs in
/// ExecStartPost, inside the user manager's 15s start timeout. mechanism: under that timeout.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// What systemd says about the run a stop report finishes: `SERVICE_RESULT`, `EXIT_STATUS`,
/// `EXIT_CODE` and `INVOCATION_ID` (ExecStopPost's), or the failed unit's `MONITOR_*` for `missed`.
pub(crate) struct Exit {
    pub result: String,
    pub status: String,
    pub code: String,
    pub invocation: String,
}

impl Exit {
    fn stop() -> Exit {
        Exit {
            result: fleet_base::var("SERVICE_RESULT"),
            status: fleet_base::var("EXIT_STATUS"),
            code: fleet_base::var("EXIT_CODE"),
            invocation: fleet_base::var("INVOCATION_ID"),
        }
    }

    /// The OnFailure= handler's view: the failed unit's result, status and invocation.
    fn missed() -> Exit {
        Exit {
            result: fleet_base::var("MONITOR_SERVICE_RESULT"),
            status: fleet_base::var("MONITOR_EXIT_STATUS"),
            invocation: fleet_base::var("MONITOR_INVOCATION_ID"),
            ..Exit::stop()
        }
    }

    fn skipped(&self) -> bool {
        self.result == "exec-condition"
    }

    /// systemd calls a death by SIGPIPE clean (result=success), and runners get it at its default
    /// (ar-10085).
    fn sigpipe(&self) -> bool {
        self.code == "killed" && self.status == "PIPE"
    }

    fn or<'a>(v: &'a str, alt: &'a str) -> &'a str {
        if v.is_empty() {
            alt
        } else {
            v
        }
    }
}

/// The status file's text after `kvs` merge into `old`, `updated` set to `now`; Err names the first
/// bad pair.
fn merge(old: &str, kvs: &[String], now: i64) -> Result<String, String> {
    let mut vals: Vec<(String, String)> = Vec::new();
    for l in old.lines().filter(|l| !l.is_empty()) {
        let (k, v) = l.split_once('=').unwrap_or((l, l));
        if KEYS.contains(&k) {
            fleet_base::json::put_key(&mut vals, k, v.to_string());
        }
    }
    for kv in kvs {
        let Some((k, v)) = kv.split_once('=') else {
            return Err(format!("report: expected key=value, got '{kv}'"));
        };
        if !KEYS.contains(&k) {
            return Err(format!(
                "report: unknown key '{k}' (allowed: {})",
                KEYS.join(" ")
            ));
        }
        // One physical line per key, or the next read splits one value into two records.
        let v = v.replace('\n', " ").replace('\r', "");
        if k == "state" && !v.is_empty() && !STATES.contains(&v.as_str()) {
            return Err(format!(
                "report: unknown state '{v}' (allowed: {})",
                STATES.join(" ")
            ));
        }
        fleet_base::json::put_key(&mut vals, k, v);
    }
    fleet_base::json::put_key(&mut vals, "updated", now.to_string());
    let get = |k: &str| vals.iter().find(|(n, _)| n == k).map_or("", |(_, v)| v);
    Ok(KEYS.iter().map(|k| format!("{k}={}\n", get(k))).collect())
}

/// Merge `kvs` into the runner's status file and replace it whole (`files::replace`, so a polling
/// reader never catches it half-written); then publish the runner's entity.
fn status_write(env: &Env, name: &str, kvs: &[String], publish_async: bool) -> Result<(), String> {
    let dir = env.state_dir.join(name);
    fs::create_dir_all(&dir).map_err(|_| format!("cannot create {}", dir.display()))?;
    let f = dir.join("status");
    let text = merge(
        &fleet_store::store::read_or_set_aside(&f)
            .ok_or_else(|| format!("cannot read {}", f.display()))?,
        kvs,
        fleet_base::clock::now(),
    )?;
    agent_core::files::replace(&f, text)
        .map_err(|e| format!("cannot replace {}: {e}", f.display()))?;
    publish(name, publish_async);
    Ok(())
}

/// Mirror one runner's status into Home Assistant (`agent-mqtt-publish --runner`, about 0.2s): the
/// summaries ride the --full and --bar timers. A start report publishes in the background, since
/// ExecStartPost sits inside the manager's 15s start timeout; every other report waits, so from
/// ExecStopPost the whole publish is bounded by `AGENTCTL_MQTT_BUDGET` (5s) rather than killed with the
/// cgroup (ar-5068, ar-8477).
fn publish(name: &str, background: bool) {
    let Some(bin) = fleet_base::which("agent-mqtt-publish") else {
        return;
    };
    let budget = fleet_base::env_set("AGENTCTL_MQTT_BUDGET").unwrap_or_else(|| "5".into());
    let mut cmd = Command::new("timeout");
    cmd.args(["-k", "1", &budget])
        .arg(bin)
        .args(["--quiet", "--runner", name])
        .env("AGENT_MQTT_TIMEOUT", "2")
        .env("AGENT_MQTT_RETRIES", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match fleet_base::spawn(&mut cmd) {
        Ok(mut child) if !background => drop(child.wait()),
        _ => {}
    }
}

/// Hold the runner's run lock until this process exits (the returned file is the lock). `start` and
/// `missed` both take it, so a Restart= start cannot seed its run while the last run's handler is
/// finishing it. A wait past [`LOCK_WAIT`] goes on unlocked.
fn run_lock(dir: &Path) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("run.lock"))
        .ok()?;
    // The lock is the open file's, so a clone's lock is this file's. The wait is on its own thread,
    // since a blocking lock cannot be given a timeout; an abandoned wait ends with the process.
    let clone = f.try_clone().ok()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || drop(tx.send(clone.lock())));
    let _ = rx.recv_timeout(LOCK_WAIT);
    Some(f)
}

/// The byte size of a log, 0 when it is missing.
fn size(p: &Path) -> u64 {
    fs::metadata(p).map_or(0, |m| m.len())
}

/// A ledger offset: the number read when it is one and not past `end` (logrotate truncated the
/// file since), else `dflt`.
fn offset(v: Option<&str>, end: u64, dflt: u64) -> u64 {
    v.and_then(super::count)
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n <= end)
        .unwrap_or(dflt)
}

/// The run file at start: `<epoch> <invocation|-> <stdout offset> <stderr offset>`, each offset where
/// the last run stopped writing (`log-mark`), since nothing writes between runs.
fn ledger_start(env: &Env, name: &str, invocation: &str) {
    let d = env.state_dir.join(name);
    let (out, err) = (
        size(&env.log(name, "stdout")),
        size(&env.log(name, "stderr")),
    );
    let mark = fs::read_to_string(d.join("log-mark")).unwrap_or_default();
    let mut m = mark.split_whitespace();
    let (out, err) = (offset(m.next(), out, out), offset(m.next(), err, err));
    if fs::create_dir_all(&d).is_ok() {
        let inv = Exit::or(invocation, "-");
        let run = d.join("run");
        let body = format!("{} {inv} {out} {err}\n", fleet_base::clock::now());
        agent_core::files::report_write(&run, fs::write(&run, body));
    }
}

/// Only what a runner name, a hex id, a systemd word or a number holds: the ledger strips what could
/// break its JSON rather than escape it.
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || "@._:-".contains(*c))
        .collect()
}

/// Append the finished run's ledger line, mark where its logs end, and remove the run file. One
/// short write to an O_APPEND file is atomic.
fn ledger_stop(env: &Env, name: &str, exit: &Exit) {
    let d = env.state_dir.join(name);
    if fs::create_dir_all(&d).is_err() {
        return;
    }
    let run = fs::read_to_string(d.join("run")).unwrap_or_default();
    let w: Vec<&str> = run.split_whitespace().collect();
    let started = w
        .first()
        .filter(|s| super::count(s).is_some())
        .map_or("null".to_string(), |s| s.to_string());
    let inv = Exit::or(&exit.invocation, w.get(1).copied().unwrap_or(""));
    let inv = if inv == "-" { "" } else { inv };
    let (eo, ee) = (
        size(&env.log(name, "stdout")),
        size(&env.log(name, "stderr")),
    );
    let (so, se) = (
        offset(w.get(2).copied(), eo, 0),
        offset(w.get(3).copied(), ee, 0),
    );
    let outcome = read_trim(&env.outcome_file(name)).unwrap_or_default();
    let line = format!(
        "{{\"name\":\"{}\",\"invocation\":\"{}\",\"started\":{started},\"finished\":{},\"result\":\"{}\",\"exit\":\"{}\",\"outcome\":\"{}\",\"out\":[{so},{eo}],\"err\":[{se},{ee}]}}\n",
        clean(name),
        clean(inv),
        fleet_base::clock::now(),
        clean(&exit.result),
        clean(&exit.status),
        clean(&outcome),
    );
    let runs = env.state_dir.join("runs.jsonl");
    agent_core::files::report_write(&runs, agent_core::files::append(&runs, line.as_bytes()));
    let mark = d.join("log-mark");
    agent_core::files::report_write(&mark, fs::write(&mark, format!("{eo} {ee}\n")));
    let _ = fs::remove_file(d.join("run"));
}

/// The start lifecycle's proof seed: a run that starts declares PENDING and is expected to overwrite
/// it, so no last-outcome means "never wired", never "ran and said nothing".
fn outcome_seed(env: &Env, name: &str) {
    let f = env.outcome_file(name);
    if f.parent().is_some_and(|d| fs::create_dir_all(d).is_ok()) {
        proof::streak_carry(&proof::Env::from_env(), name);
        agent_core::files::report_write(&f, fs::write(&f, "PENDING"));
    }
}

/// A run that exited still PENDING: STALLED, or FAILED when an OOM kill or a SIGPIPE gave it no chance
/// to say anything (ar-9313). Through proof's report, so the activity line has a reason and the pass
/// counts toward the bad streak (ar-6922).
fn outcome_promote(env: &Env, name: &str, exit: &Exit) {
    if read_trim(&env.outcome_file(name)).as_deref() != Some("PENDING") {
        return;
    }
    let by = if exit.sigpipe() {
        Some("SIGPIPE")
    } else {
        (exit.result == "oom-kill").then_some("the OOM killer")
    };
    let tail = format!(
        "(result={} exit={})",
        Exit::or(&exit.result, "unknown"),
        Exit::or(&exit.status, "?")
    );
    let (verdict, why) = match by {
        Some(by) => ("FAILED", format!("killed by {by} {tail}")),
        None => (
            "STALLED",
            format!("exited without reporting an outcome {tail}"),
        ),
    };
    proof::report(&proof::Env::from_env(), name, verdict, "", &[why]);
}

/// The stop lifecycle's status pairs, its proof promotion and ledger line, and the end of this run's
/// arguments. True when a run started with arguments ended (a queued job item's), so the report wakes
/// a kick for the next job once the status is written (ar-12166).
fn stop(env: &Env, name: &str, exit: &Exit, kvs: &mut Vec<String>) -> bool {
    if exit.skipped() {
        // a runners hold or a lease held elsewhere: no fault, and not a run
        kvs.extend(liveness::skip_kvs(env, name));
    } else if exit.sigpipe() {
        kvs.push("state=error".into());
        kvs.push(format!(
            "detail=result={} exit=PIPE (killed by SIGPIPE)",
            Exit::or(&exit.result, "success")
        ));
    } else if !exit.result.is_empty() && exit.result != "success" {
        kvs.push("state=error".into());
        kvs.push(format!(
            "detail=result={} exit={}",
            exit.result,
            Exit::or(&exit.status, "?")
        ));
    } else {
        kvs.push("state=idle".into());
        kvs.push("detail=".into());
    }
    outcome_promote(env, name, exit);
    if !exit.skipped() {
        ledger_stop(env, name, exit);
    }
    stop_args(env, name, exit)
}

/// The stop report's end of a run's arguments (`start -- ARGS`): the next start writes its own. Then
/// it marks this invocation stopped: past here the unit only reads deactivating until the hook exits
/// ([`super::control::busy`]).
fn stop_args(env: &Env, name: &str, exit: &Exit) -> bool {
    let args = env.state(name, "args");
    let freed = !exit.skipped() && args.exists();
    let _ = fs::remove_file(args);
    if !exit.invocation.is_empty() {
        let f = env.state(name, "stopped");
        agent_core::files::report_write(&f, fs::write(&f, format!("{}\n", exit.invocation)));
    }
    freed
}

/// The OnFailure= handler acts only while the run file still names the failed invocation: systemd-oomd
/// kills the whole cgroup, ExecStopPost with it, so that run stayed PENDING with no ledger line. After a
/// stop that ran, or once a restart started the next run, it does nothing.
fn missed_run(env: &Env, name: &str, invocation: &str) -> bool {
    let run = fs::read_to_string(env.state(name, "run")).unwrap_or_default();
    let inv = run.split_whitespace().nth(1).unwrap_or("");
    !invocation.is_empty() && inv == invocation
}

/// What `report`'s words ask for.
struct Ask {
    name: String,
    lifecycle: String,
    kvs: Vec<String>,
}

fn parse(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask {
        name: fleet_base::var("AGENTCTL_NAME"),
        lifecycle: String::new(),
        kvs: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(w) = it.next() {
        match w.as_str() {
            "--name" => a.name = it.next().cloned().unwrap_or_default(),
            "--lifecycle" => a.lifecycle = it.next().cloned().unwrap_or_default(),
            "--" => a.kvs.extend(it.by_ref().cloned()),
            f if f.starts_with('-') => return Err(format!("report: unknown flag: {f}")),
            kv => a.kvs.push(kv.to_string()),
        }
    }
    if a.name.is_empty() {
        return Err(
            "report: no agent name (pass --name, or run under systemd where AGENTCTL_NAME is set)"
                .into(),
        );
    }
    if !["", "start", "stop", "missed"].contains(&a.lifecycle.as_str()) {
        return Err(format!(
            "report: unknown lifecycle '{}' (start|stop|missed)",
            a.lifecycle
        ));
    }
    // Checked before any lifecycle acts, so a bad pair leaves no half-done envelope.
    merge("", &a.kvs, 0)?;
    Ok(a)
}

/// `agentctl report [--name N] [--lifecycle start|stop|missed] [k=v ...]`.
pub(crate) fn report(env: &Env, args: &[String]) -> i32 {
    let mut a = match parse(args) {
        Ok(a) => a,
        Err(e) => return super::die(&e),
    };
    let name = a.name.clone();
    let mut freed = false;
    let _lock;
    match a.lifecycle.as_str() {
        "start" => {
            // `project` is kept across fires; item, detail and next were the last run's.
            a.kvs
                .extend(["state=working", "item=", "detail=", "next="].map(String::from));
            _lock = run_lock(&env.state_dir.join(&name));
            outcome_seed(env, &name);
            for f in ["skip_streak", "lease_skip", "skip_since"] {
                let _ = fs::remove_file(env.state(&name, f));
            }
            ledger_start(env, &name, &fleet_base::var("INVOCATION_ID"));
        }
        "missed" => {
            let exit = Exit::missed();
            _lock = run_lock(&env.state_dir.join(&name));
            if !missed_run(env, &name, &exit.invocation) {
                return 0;
            }
            freed = stop(env, &name, &exit, &mut a.kvs);
        }
        "stop" => freed = stop(env, &name, &Exit::stop(), &mut a.kvs),
        _ => {}
    }
    if a.kvs.is_empty() {
        return match a.lifecycle.as_str() {
            "stop" | "missed" => 0,
            _ => super::die("report: nothing to report (pass key=value or --lifecycle)"),
        };
    }
    if let Err(e) = status_write(env, &name, &a.kvs, a.lifecycle == "start") {
        return super::die(&e);
    }
    if freed {
        // Last, after the arguments are gone and the status is written: the kick starts the next job.
        crate::ask::sys::dispatch_wake(&format!(
            "{name} stopped: its runner is free for the next queued job"
        ));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_write_merges_into_the_file_and_keeps_its_key_order() {
        let old = "state=ok\nproject=dotfiles\nitem=old\ndetail=\nnext=\nupdated=1\nstray=x\n";
        let got = merge(old, &kv(&["item=new\nline", "state=working"]), 9).unwrap();
        assert_eq!(
            got,
            "state=working\nproject=dotfiles\nitem=new line\ndetail=\nnext=\nupdated=9\n"
        );
    }

    #[test]
    fn a_bad_pair_names_itself() {
        assert_eq!(
            merge("", &kv(&["bogus=1"]), 0).unwrap_err(),
            "report: unknown key 'bogus' (allowed: state project item detail next updated)"
        );
        assert!(merge("", &kv(&["state=sleeping"]), 0)
            .unwrap_err()
            .starts_with("report: unknown state 'sleeping'"));
        assert_eq!(
            merge("", &kv(&["word"]), 0).unwrap_err(),
            "report: expected key=value, got 'word'"
        );
        assert!(merge("", &kv(&["state="]), 0).is_ok());
    }

    #[test]
    fn an_offset_past_the_end_reads_as_the_default() {
        assert_eq!(offset(Some("10"), 20, 0), 10);
        assert_eq!(offset(Some("30"), 20, 0), 0);
        assert_eq!(offset(Some("x"), 20, 20), 20);
        assert_eq!(offset(None, 20, 7), 7);
        assert_eq!(clean("a b\"c{}@1.2:3-_"), "abc@1.2:3-_");
    }
}
