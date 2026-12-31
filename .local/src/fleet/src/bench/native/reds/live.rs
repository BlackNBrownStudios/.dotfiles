//! What is red now, read only: a scheduled runner's FAILED or STALLED verdict, a failed user unit,
//! a Sentinel watch held at TRIP, a runner stderr error that recurs, a cc:red_now item, and the
//! aggregate alert watch's firing alerts. reds_json reads them as its live keys, and fleet-triage
//! files and retires its rows from them (lib/core.sh's one-line wrappers, until P23).

use super::super::{conf, io};
use super::{set, state};
use crate::bench::{routes, triage, watch};
use fleet_base::ere::Ere;
use fleet_base::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The agentctl state dir, in agentctl's precedence (agent-proof.sh proof_state_dir).
pub fn state_dir() -> PathBuf {
    fleet_store::proof::Env::from_env().state_dir
}

/// The quarantine store: `SENTINEL_QUARANTINE`, else the store's; None when neither can be read.
pub fn quarantine_dir() -> Option<String> {
    match std::env::var("SENTINEL_QUARANTINE")
        .ok()
        .filter(|v| !v.is_empty())
    {
        Some(d) => Some(d),
        None => agent_core::store::dir("quarantine")
            .ok()
            .map(|p| p.display().to_string()),
    }
}

/// The watch half of the reds (triage.rs WatchReds) as this run's settings give it: the routes
/// settings, the quarantine store, the off projects (none passed when they cannot be read, so a
/// watch with a project says so and files as on), the priority words a watch level ranks on, the
/// patience at TRIP, and the alerts the aggregate watch lists. A paused, off or stale watch is no
/// live red: Sentinel stopped polling a stale one (razer-laptop's frozen 11-19
/// home-k3s-kubeconfig-cert trip filed #high hc-1376 on 11-30 while the lease holder read OK), and
/// the human turned an off one's project off (ar-7109).
pub fn watch_reds() -> Result<triage::WatchReds, String> {
    let watches = agent_core::store::dir("watches")
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Ok(triage::WatchReds {
        ctx: routes::Ctx::from_env(&routes::process_env, &watches)?,
        quarantine: quarantine_dir().unwrap_or_default(),
        off: crate::switches::off_list().ok(),
        prio: agent_core::priority::words()
            .iter()
            .map(|w| w.to_string())
            .collect(),
        after: conf::whole("TRIAGE_WATCH_AFTER")?,
        high_after: conf::whole("TRIAGE_WATCH_HIGH_AFTER")?,
        alerts: alerts(),
    })
}

/// Bash `read -r a b rest`: the first two blank-separated words and the rest, its outer blanks cut.
fn read3(line: &str) -> (&str, &str, &str) {
    let blank = |c: char| c == ' ' || c == '\t';
    let mut rest = line.trim_matches(blank);
    let mut word = || {
        let w = rest.split(blank).next().unwrap_or("");
        rest = rest[w.len()..].trim_start_matches(blank);
        w
    };
    let (a, b) = (word(), word());
    (a, b, rest)
}

/// An alert row's id: the id, then its kind joined by "/", cut to a token a board title can carry;
/// [`alerts`] and [`alert_trip`] both cut a probe line with it, so the two agree.
pub fn alert_id(id: &str, kind: &str) -> String {
    let whole = if kind.is_empty() {
        id.to_string()
    } else {
        format!("{id}/{}", kind.replace(' ', "/"))
    };
    whole
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '.' | '_' | '/' | '-' => c,
            _ => '_',
        })
        .collect()
}

/// The aggregate watch's `since: <epoch> <name> <id> [kind]` lines as (epoch, name, row id).
fn since_lines(out: &str) -> Vec<(i64, String, String)> {
    out.lines()
        .filter_map(|l| l.strip_prefix("since: "))
        .filter_map(|l| {
            let (t, rest) = l.trim_start().split_once(' ').unwrap_or((l.trim(), ""));
            let t = t.parse().ok().filter(|_| agent_core::digits(t))?;
            let (name, id, kind) = read3(rest);
            Some((t, name.to_string(), alert_id(id, kind)))
        })
        .collect()
}

fn alert_out() -> PathBuf {
    state().join(format!("{}.out", set("TRIAGE_ALERT_WATCH")))
}

/// "<alertname> TAB <id> TAB <firing start>" for each alert the aggregate watch (TRIAGE_ALERT_WATCH)
/// lists in its evidence, one probe line each: the alert name, then its host or other label, then
/// an optional kind. Nothing unless the watch is TRIP and its evidence names an alert. The firing
/// start is the earliest `since:` line the probe printed for the row, empty when none, and dates the
/// row's title (ar-9641).
pub fn alerts() -> String {
    let st = state().join(format!("{}.state", set("TRIAGE_ALERT_WATCH")));
    let Some(out) = (fleet_base::text::cat(st.display().to_string()).as_deref() == Some("TRIP"))
        .then(|| std::fs::read_to_string(alert_out()).ok())
        .flatten()
    else {
        return String::new();
    };
    let mut fired: BTreeMap<String, i64> = BTreeMap::new();
    for (t, name, a) in since_lines(&out) {
        let e = fired.entry(format!("{name} {a}")).or_insert(t);
        *e = (*e).min(t);
    }
    let name_ok = Ere::new("^[A-Za-z][A-Za-z0-9_]*$");
    // the first line is the verdict, the "fleet=fix firing:" line the probe's own summary
    let rows: BTreeSet<(String, String)> = out
        .lines()
        .skip(1)
        .take_while(|l| !l.starts_with("fleet=fix firing: "))
        .map(read3)
        .filter(|(name, id, _)| name_ok.is_match(name) && !id.is_empty())
        .map(|(name, id, kind)| (name.to_string(), alert_id(id, kind)))
        .collect();
    rows.into_iter()
        .map(|(name, a)| {
            let t = fired
                .get(&format!("{name} {a}"))
                .map_or(String::new(), |t| t.to_string());
            format!("{name}\t{a}\t{t}\n")
        })
        .collect()
}

/// The epoch an alert row's alert started firing: the earliest `since:` line for it; None for any
/// other row or a row with no since line. So an alert that cleared and fired again counts its tries
/// from this firing, as a watch's trip does (ar-4064: ConvergenceDrift's earlier firings' fixes spent
/// its tries two hours in, 2026-11-30).
pub fn alert_trip(key: &str) -> Option<i64> {
    let r = key.strip_prefix("check(alert): ")?;
    let r = r.strip_suffix(" firing").unwrap_or(r);
    let (name, id) = (
        r.split(' ').next().unwrap_or(r),
        r.split_once(' ').map_or(r, |(_, i)| i),
    );
    let out = std::fs::read_to_string(alert_out()).ok()?;
    since_lines(&out)
        .into_iter()
        .filter(|(_, n, a)| n == name && a == id)
        .map(|(t, _, _)| t)
        .min()
}

/// "<unit> TAB <Result> TAB <LoadState> TAB <Transient>" for each failed user unit; None when
/// systemctl cannot list them, so a reader can tell "none failed" from "could not read".
pub fn failed_units() -> Option<String> {
    let sc = io::words(&conf::get("TRIAGE_SYSTEMCTL"));
    let argv = |extra: &[&str]| -> Vec<String> {
        let mut a = sc.clone();
        a.push("--user".into());
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    };
    let call = |a: Vec<String>, any: bool| {
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        if any {
            Some(io::command_any(&a))
        } else {
            io::command_ok(&a)
        }
    };
    let list = call(
        argv(&["list-units", "--failed", "--plain", "--no-legend"]),
        false,
    )?;
    let mut out = String::new();
    for u in list.lines().filter_map(|l| l.split_whitespace().next()) {
        let show = |p: &str| {
            let v = call(argv(&["show", "-p", p, "--value", u]), true).unwrap_or_default();
            v.trim_end_matches('\n').to_string()
        };
        out += &format!(
            "{u}\t{}\t{}\t{}\n",
            show("Result"),
            show("LoadState"),
            show("Transient")
        );
    }
    Some(out)
}

/// The `keys` a runner conf sets, read as sourcing it sets them (`agent_core::conf`).
pub fn conf_kv(text: &str, keys: &[&str]) -> HashMap<String, String> {
    agent_core::conf::kv(text, keys, &agent_core::session::home().to_string_lossy())
}

/// The runner confs of LEDGER_CONF_DIR, by name, as the glob `*.conf` lists them.
pub fn confs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(conf::get("LEDGER_CONF_DIR"))
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    v.retain(|p| {
        let hidden = p
            .file_name()
            .is_some_and(|n| n.as_encoded_bytes()[0] == b'.');
        !hidden && p.extension().is_some_and(|x| x == "conf") && p.exists()
    });
    v.sort();
    v
}

/// The runner's name when it is scheduled, None for one fired by hand: fleet-liveness's roster. A
/// retired runner keeps its state dir, and a conf with no SCHEDULE or AUTOSTART=yes is fired by
/// hand, so neither can count as bad.
pub fn scheduled_runner(c: &Path, text: &str) -> Option<String> {
    let kv = conf_kv(text, &["NAME", "SCHEDULE", "AUTOSTART"]);
    let set = |k: &str| kv.get(k).map_or("", |v| v.trim());
    (!set("SCHEDULE").is_empty() || set("AUTOSTART") == "yes").then(|| {
        Some(set("NAME"))
            .filter(|n| !n.is_empty())
            .map_or_else(|| agent_core::paths::file_stem(c), str::to_string)
    })
}

/// Name and verdict (tab-separated) of each scheduled runner this machine reads a verdict of; the
/// verdict is empty when its last-outcome is unread. A singleton runner runs only on the holder of
/// the lease its conf names, so off that holder its last-outcome is whatever it said before the
/// lease moved (ar-6922: comms STALLED filed from an 11-19 verdict while the holder ran it WORKED).
/// Off its lease's holder (fleet-lease tenure --lane exit 1: another machine holds it, or was the
/// last one read to) a runner is skipped, as in agentctl liveness; an unknown holder (exit 2) or no
/// fleet-lease counts it, as a fault detector errs loud.
/// On the holder, a verdict written before this machine's tenure began is skipped too: its next
/// run here writes a fresh one (ar-4272: nightly-measure reopened from a 12-02 FAILED after the
/// workstation took `fleet` back on 2026-12-05).
pub fn runner_verdicts(sd: &Path) -> String {
    let settings = fleet_base::checkout::settings().ok();
    let mut out = String::new();
    for c in confs() {
        let Ok(text) = std::fs::read_to_string(&c) else {
            continue;
        };
        if conf_kv(&text, &["KIND"])
            .get("KIND")
            .is_some_and(|k| k == "call")
        {
            continue;
        }
        let lane = agent_core::paths::file_stem(&c);
        if settings
            .as_ref()
            .is_some_and(|s| s.runner_enabled(&lane, &c) == "no")
        {
            continue;
        }
        let Some(name) = scheduled_runner(&c, &text) else {
            continue;
        };
        let (rc, tenure) = lease_tenure(&["--lane", &lane]);
        if rc == 1 {
            continue;
        }
        let (v, at) = last_outcome(&sd.join(&name).join("last-outcome"));
        if rc == 0 && matches!((tenure, at), (Some(t), Some(a)) if a < t) {
            continue;
        }
        out += &format!("{name}\t{v}\n");
    }
    out
}

/// `fleet-lease tenure` of the fleet lease, or with `--lane <lane>` of the lease that lane's conf names: its exit (127 with no fleet-lease) and the epoch this
/// machine's tenure began, when it printed one.
pub fn lease_tenure(of: &[&str]) -> (i32, Option<i64>) {
    let ten = fleet_base::output(
        std::process::Command::new(fleet_store::hosts::lease_tool())
            .arg("tenure")
            .args(of)
            .env("AGENTCTL_CONF_DIR", conf::get("LEDGER_CONF_DIR"))
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    let (rc, ten) = match ten {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).trim().to_string(),
        ),
        Err(_) => (127, String::new()),
    };
    let tenure = ten.parse::<i64>().ok().filter(|_| agent_core::digits(&ten));
    (rc, tenure)
}

/// A runner's last-outcome file: its verdict (the first word, "" when unread) and when it was written.
fn last_outcome(last: &Path) -> (String, Option<i64>) {
    let v = std::fs::read_to_string(last)
        .ok()
        .and_then(|t| {
            t.lines()
                .next()
                .and_then(|l| l.split_whitespace().next())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let at = std::fs::metadata(last)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    (v, at)
}

/// key, text and priority for each scheduled runner whose last-outcome is FAILED (#high) or
/// STALLED (#low), with the reason from its newest matching activity.log line. One bad pass is a
/// row, with no bad_streak debounce (ar-7123), and the row's key dedups the next pass's filing. The
/// reason is cut at 200 bytes, room for a cause that names its PR (ar-9301: at 100 it lost the PR).
fn runner_rows() -> String {
    let sd = state_dir();
    let (stamp, why) = (
        Ere::new(r"^\[([0-9-]{10})[^]]*\] outcome=[A-Z]+ ?"),
        Ere::new(r"^([0-9-]{10}) .* (why: .*)$"),
    );
    let mut out = String::new();
    for l in runner_verdicts(&sd).lines() {
        let (name, v) = l.split_once('\t').unwrap_or((l, ""));
        if !matches!(v, "FAILED" | "STALLED") {
            continue;
        }
        let log = std::fs::read_to_string(sd.join(name).join("activity.log")).unwrap_or_default();
        let detail = log
            .lines()
            .rev()
            .find(|l| l.contains(&format!("outcome={v}")))
            .map(|l| why.substitute(&stamp.substitute(l, r"\1 ", false), r"\1 \2", false))
            .map(|d| json::head(&d, 200).to_string())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "no detail".into());
        let prio = if v == "FAILED" { "#high" } else { "#low" };
        out += &format!("fix(runner): {name} is\tfix(runner): {name} is {v}: {detail}\t{prio}\n");
    }
    out
}

/// The agentctl unit of each runner whose failed run a job item in `running` (the queue's running
/// dir) owns: the runner hands a failed job to a session item (JOB_FAIL=session) and its last-outcome
/// was written at or after the item started, so the verdict is that item's run. Dispatch's reap then
/// files the session item and resets the unit (jobs.rs reap_job); a refused filing leaves the unit
/// failed once the item has left running, and the next pass files it. Read before the reap, the unit
/// was a second red for one failed step (ar-11926: triage filed deploy-step's unit 14s after the step
/// exited 1). Left open: the reap moves the item to done before its `agent-queue add` and reset, so a
/// pass inside that one call still files the unit.
fn reaping_units(running: &Path, sd: &Path, owns: impl Fn(&str) -> bool) -> BTreeSet<String> {
    use fleet_store::queue::store;
    store::items_in(running)
        .iter()
        .filter(|f| store::field(f, "mode") == "job")
        .filter_map(|f| {
            let run = store::field(f, "run");
            let r = run.split_whitespace().next()?.to_string();
            let started = fleet_base::clock::epoch_of(&store::field(f, "started"))?;
            let (_, at) = last_outcome(&sd.join(&r).join("last-outcome"));
            (owns(&r) && at? >= started).then(|| format!("agentctl@{r}.service"))
        })
        .collect()
}

/// key, text and priority for each runtime fault that persists: a runner row, a failed user unit
/// less the ones `gone` names (triage_reset_gone cleared them, or on a dry run would), and a watch
/// held at TRIP or ERROR past its patience (WatchReds rows; a quarantine files no row until its UNTIL unless
/// the probe names a red it was not taken on, ar-3916). A runner unit a job item still waiting on its
/// reap holds is that item's, not a row ([`reaping_units`]).
pub fn triage_rows(now: i64, gone: &str, reds: Option<&triage::WatchReds>) -> String {
    let queue = agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue");
    let reaping = reaping_units(
        &queue.join("running"),
        &state_dir(),
        crate::dispatch::jobs::runner_opens_session,
    );
    let mut skip: BTreeSet<&str> = gone.lines().filter(|l| !l.is_empty()).collect();
    skip.extend(reaping.iter().map(String::as_str));
    let mut out = runner_rows();
    out += &triage::unit_rows(&failed_units().unwrap_or_default(), &skip);
    if let Some(r) = reds {
        out += &r.rows(now);
    }
    out
}

/// A triage pass's one read (`--read`, TRIAGE_LOG_READ, and its kept lines on stdin): Some(lines)
/// to answer from, Some(None) when that read failed, None outside a pass.
pub type Snap = Option<Option<String>>;

/// Each readable run of the last TRIAGE_LOG_HOURS and the error lines it logged (triage.rs
/// log_lines); None when runs.jsonl cannot be read. In a triage pass it answers from `snap`.
pub fn log_lines(now: i64, snap: &Snap) -> Option<Vec<u8>> {
    if let Some(kept) = snap {
        return kept.as_ref().map(|t| t.clone().into_bytes());
    }
    let sd = state_dir();
    if !agent_core::paths::readable(&sd.join("runs.jsonl")) {
        return None;
    }
    let since = now - conf::whole("TRIAGE_LOG_HOURS").ok()? * 3600;
    triage::log_lines(
        &sd,
        since,
        &conf::get("TRIAGE_ERR_RE"),
        &conf::get("TRIAGE_INFO_RE"),
    )
    .map_err(|e| io::say(&e))
    .ok()
}

/// One row per runner stderr error signature seen in BENCH_GUARD_RECUR or more runs of the window,
/// one of them among the runner's newest that many (triage.rs Logs::rows). A signature whose line
/// names its runner's recorded failure why is that runner's fault, keyed on its runner row.
pub fn log_rows(now: i64, snap: &Snap) -> Vec<u8> {
    let recur = conf::whole("BENCH_GUARD_RECUR").unwrap_or(0).max(0) as usize;
    let lines = log_lines(now, snap).unwrap_or_default();
    let (sd, norm) = (state_dir(), watch::Sed::log_norm());
    triage::logs(&lines, recur).rows(recur, |r| triage::runner_why(&sd, r, &norm))
}

/// The cc:red_now items red now and TRIAGE_WATCH_AFTER ago, the same patience a watch gets, as the
/// rule has no "since" to read; None when Prometheus cannot answer.
pub fn red_items(now: i64) -> Option<String> {
    let after = conf::get("TRIAGE_WATCH_AFTER");
    let q = format!("cc:red_now and (cc:red_now offset {after}s)");
    let out = agent_core::prom::q(&q, Some(&now.to_string())).ok()?;
    let v = json::parse(&out)?;
    Some(
        v.at("data")
            .at("result")
            .items()
            .iter()
            .filter_map(|r| r.at("metric").at("item").as_str().map(|i| format!("{i}\n")))
            .collect(),
    )
}

/// TRIAGE_RED_CMD's items: the built-in read for `bench_red_items`, else that command given the epoch.
pub fn red_cmd(now: i64) -> Option<String> {
    let cmd = conf::get("TRIAGE_RED_CMD");
    if cmd == "bench_red_items" {
        return red_items(now);
    }
    let mut argv = io::words(&cmd);
    argv.push(now.to_string());
    io::command_ok(&argv.iter().map(String::as_str).collect::<Vec<_>>())
}

/// A row for each cc:red_now item with no state on this machine (triage.rs red_rows), each dated
/// from TRIAGE_RED_SINCE_FILE (red_since, ar-9641). Only `keep`, a triage pass that files,
/// rewrites that file, and not when the read failed: a read that failed lists no reds, and keeping
/// it would mark each one gone. In a triage pass it answers from `snap`.
pub fn red_rows(now: i64, keep: bool, snap: &Snap) -> String {
    let (items, keep) = match snap {
        Some(kept) => (kept.clone().unwrap_or_default(), keep && kept.is_some()),
        None => match red_cmd(now) {
            Some(i) => (i, keep),
            None => (String::new(), false),
        },
    };
    let items = format!("{}\n", items.trim_end_matches('\n'));
    let gap = conf::whole("TRIAGE_RED_GAP").unwrap_or(0);
    crate::bench::reds_ops::red_rows(
        &items,
        &state(),
        Path::new(&conf::get("LEDGER_CONF_DIR")),
        &conf::get("TRIAGE_RED_SINCE_FILE"),
        now,
        gap,
        keep,
    )
}

/// The row key of each thing red right now: every triage row, every hold, plus every watch at TRIP
/// whatever its age, so a fix that came back counts before triage would file it. Sorted, unique.
pub fn reds_live(now: i64, holds: &[json::Value], reds: Option<&triage::WatchReds>) -> Vec<String> {
    let rows = triage_rows(now, "", reds)
        + &String::from_utf8_lossy(&log_rows(now, &None))
        + &red_rows(now, false, &None);
    let mut live: BTreeSet<String> = rows
        .lines()
        .map(|l| l.split('\t').next().unwrap_or("").to_string())
        .collect();
    for h in holds {
        match crate::bench::chain_view::hold_key(h) {
            Ok(k) => {
                live.insert(k);
            }
            Err(e) => io::say(&e),
        }
    }
    if let Some(r) = reds {
        live.extend(r.keys("TRIP").lines().map(str::to_string));
    }
    live.remove("");
    live.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_job_item_holds_its_runners_failed_unit_until_the_reap() {
        use fleet_base::test_util::{write, Scratch};
        let (q, sd) = (Scratch::new("reaping-q"), Scratch::new("reaping-sd"));
        let item = |n: &str, head: &str| write(&q.0.join(n), &format!("{head}---\nbody\n"));
        let at = "started: 2000-01-01T00:00:00Z\n";
        item(
            "1-a.md",
            &format!("slug: a\nmode: job\nrun: deploy-step a\n{at}"),
        );
        item(
            "2-b.md",
            &format!("slug: b\nmode: oneshot\nrun: game-build b\n{at}"),
        );
        item("3-c.md", &format!("slug: c\nmode: job\n{at}"));
        item(
            "4-d.md",
            &format!("slug: d\n---\nmode: job\nrun: gc d\n{at}"),
        );
        item(
            "5-e.md",
            &format!("slug: e\nmode: job\nrun: no-session e\n{at}"),
        );
        item("6-f.md", "slug: f\nmode: job\nrun: no-start f\n");
        for r in ["deploy-step", "game-build", "gc", "no-session", "no-start"] {
            write(&sd.0.join(r).join("last-outcome"), "FAILED\n");
        }
        let owns = |r: &str| r != "no-session";
        assert_eq!(
            reaping_units(&q.0, &sd.0, owns),
            ["agentctl@deploy-step.service".to_string()].into(),
            "a session item, no run, a body line, a runner with no JOB_FAIL=session or no start names none"
        );
        let late = Scratch::new("reaping-late");
        write(
            &late.0.join("1-a.md"),
            "slug: a\nmode: job\nrun: deploy-step a\nstarted: 2999-01-01T00:00:00Z\n---\n",
        );
        assert!(
            reaping_units(&late.0, &sd.0, owns).is_empty(),
            "a verdict older than the item's start is an earlier run's failure, still triage's"
        );
        assert!(reaping_units(&q.0.join("missing"), &sd.0, owns).is_empty());
    }

    #[test]
    fn a_runner_is_scheduled_by_its_schedule_or_autostart() {
        let name = |text: &str| scheduled_runner(Path::new("/x/c.conf"), text);
        assert_eq!(name("NAME=x\nSCHEDULE=\"daily\"\n").as_deref(), Some("x"));
        assert_eq!(name("AUTOSTART=yes\n").as_deref(), Some("c"));
        assert_eq!(name("SCHEDULE=\"\"\nNAME=x\n"), None);
        // read as the shell sources it, where a line-prefix scan kept the quotes or missed the line
        assert_eq!(name("NAME='x'\nSCHEDULE=daily\n").as_deref(), Some("x"));
        assert_eq!(
            name("NAME=x\nNAME=y\nexport AUTOSTART=yes\n").as_deref(),
            Some("y")
        );
    }
}
