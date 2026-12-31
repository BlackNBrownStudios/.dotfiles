//! agent-web's two site checks, which time every tab of every site host with agent-web-shot
//! (`--login --kept --time --every-tab --budget`) against the budgets in
//! `.local/src/agent-web/deploy-check.conf`:
//!
//! - `agent-web-deploy-check`: dotfiles-autopull runs it once it has restarted agent-web on a new
//!   binary (deploy_check). It waits for the restarted server's /healthz on the port its unit gives
//!   it, then times the site twice: just after the start (cold: the kept reads loaded from the stop)
//!   against COLD_MS, then on the warm server against WARM_MS. --kept has agent-web answer each
//!   request from its kept reads and start no refresh, so the check costs no reread of every cache
//!   (ar-9704). It prints each pass's `<ms> <host> #<tab>` lines, then one summary line. Exit 0 every
//!   tab within budget, 1 a tab over it (or not drawn, or drawn as another tab), 2 it or a pass of it
//!   could not run (no conf, the server never answered, agent-web-shot failed).
//! - `agent-web-seat-check`: the probe of the Sentinel watch agent-web-seat, the guard between
//!   deploys (plan how-are-we-at-merry-bengio, P10). It times the tabs against WARM_MS, and counts the
//!   operator audit log's entries made from the web (`via: web`) in the last SEAT_HOURS whose outcome
//!   is not ok (`write.refused` too), from no earlier than the watch's fix watermark SENTINEL_SINCE
//!   (`watch-companion-loop resolve`; ~/.config/agentctl/SENTINEL.md, Fix watermark). Exit 0 both
//!   clean; 1 a tab over budget or a failed command, with a `reason:` line; 2 a reading could not be
//!   taken, with an `unreadable:` line (Sentinel reads it UNKNOWN, not a trip).
//!
//! Env: AGENT_WEB_DEPLOY_CHECK_CONF (the conf), AGENT_WEB_SHOT (the agent-web-shot to run, default
//! this checkout's), AGENT_AUDIT_LOG (the audit log, default actions.jsonl in the audit store).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fleet_base::env_set;
use fleet_base::json;

/// The checks' budgets: the most ms any tab may take, cold and warm.
#[derive(Debug, Default, PartialEq)]
struct Budgets {
    cold: Option<u64>,
    warm: Option<u64>,
}

/// `KEY=<whole number>` lines of the conf; any other line or value is no budget.
fn budgets(text: &str) -> Budgets {
    let mut b = Budgets::default();
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once('=') else {
            continue;
        };
        let n = v
            .parse()
            .ok()
            .filter(|_| v.bytes().all(|c| c.is_ascii_digit()));
        match k {
            "COLD_MS" => b.cold = n,
            "WARM_MS" => b.warm = n,
            _ => {}
        }
    }
    b
}

fn conf_path(local: Option<&Path>) -> PathBuf {
    env_set("AGENT_WEB_DEPLOY_CHECK_CONF").map_or_else(
        || {
            local
                .unwrap_or(Path::new(".local"))
                .join("src/agent-web/deploy-check.conf")
        },
        PathBuf::from,
    )
}

/// What one agent-web-shot run said.
#[derive(Debug, Default, PartialEq)]
struct Shot {
    /// Its `<ms> <page>` lines.
    out: String,
    rc: i32,
    /// The pages over budget with their ms, from its stderr's last `over` line; empty when none.
    over: String,
    /// `<page> <ms> ms`, the slowest line; empty when none.
    slowest: String,
    /// Its last stderr line, the why of a failed run.
    last: String,
}

impl Shot {
    fn read(out: &str, err: &str, rc: i32, budget: u64) -> Shot {
        let over_tag = format!("agent-web-shot: over {budget} ms: ");
        let over = err
            .lines()
            .rev()
            .find_map(|l| l.strip_prefix(&over_tag))
            .unwrap_or_default();
        let slowest = self::timed(out)
            .max_by_key(|(ms, _)| *ms)
            .map(|(ms, page)| format!("{page} {ms} ms"))
            .unwrap_or_default();
        Shot {
            out: out.trim_end_matches('\n').to_string(),
            rc,
            over: over.to_string(),
            slowest,
            last: err.lines().last().unwrap_or_default().to_string(),
        }
    }

    fn timed_count(&self) -> usize {
        timed(&self.out).count()
    }
}

/// The `<ms> <page>` lines of a run, as numbers and pages.
fn timed(out: &str) -> impl Iterator<Item = (u64, &str)> {
    out.lines().filter_map(|l| {
        let (ms, page) = l.split_once(' ').unwrap_or((l, ""));
        Some((ms.parse().ok()?, page))
    })
}

/// One `--login --kept --time --every-tab --budget <budget>` run, under `timeout <secs>` when given,
/// in `tmp`, a dir of the caller's own that it removes. Not the caller's TMPDIR: autopull started
/// from fleet-state inherits TMPDIR=%t/fleet-state, which systemd removes when that unit stops, and
/// four checks on 2026-12-07 exited 2 "cannot make a temp file".
fn shot(local: Option<&Path>, budget: u64, secs: Option<u64>, tmp: &Path) -> Shot {
    let bin = local.map(|l| l.join("bin"));
    let shot = env_set("AGENT_WEB_SHOT").map_or_else(
        || {
            bin.as_deref()
                .unwrap_or(Path::new("."))
                .join("agent-web-shot")
        },
        PathBuf::from,
    );
    let mut c = match secs {
        Some(s) => {
            let mut c = Command::new("timeout");
            c.arg(s.to_string()).arg(&shot);
            c
        }
        None => Command::new(&shot),
    };
    c.args([
        "--login",
        "--kept",
        "--time",
        "--every-tab",
        "--budget",
        &budget.to_string(),
    ])
    .env("TMPDIR", tmp)
    .stdin(Stdio::null());
    // agent-web-shot --login runs fleet-lease; a unit's, a runner's or a probe's PATH may lack ~/.local/bin.
    if let Some(b) = &bin {
        c.env(
            "PATH",
            format!("{}:{}", b.display(), fleet_base::var("PATH")),
        );
    }
    match fleet_base::output(&mut c) {
        Ok(o) => Shot::read(
            &String::from_utf8_lossy(&o.stdout),
            &String::from_utf8_lossy(&o.stderr),
            fleet_base::rc_of(o.status),
            budget,
        ),
        Err(e) => Shot {
            rc: 127,
            last: format!("{}: {e}", shot.display()),
            ..Shot::default()
        },
    }
}

/// A temp dir of the check's own under /tmp, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Option<TempDir> {
        let p = PathBuf::from(format!("/tmp/{prefix}.{}", std::process::id()));
        std::fs::create_dir(&p).ok().map(|()| TempDir(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub mod deploy {
    use super::*;

    const UNIT: &str = "agent-web.service";
    /// How many seconds the restarted server gets to answer /healthz. The unit is Type=simple, so
    /// systemd sends no ready event; curl's own retry is the wait, bounded by this.
    /// mechanism: a guard on a server that never comes up, not an operator setting
    const READY_SECS: &str = "60";

    /// The port in the unit's own AGENT_WEB_ADDR, else agent-web's default. Only that one word is
    /// kept: the unit's environment holds tokens, and nothing else of it is printed.
    pub(super) fn port(environment: &str) -> String {
        environment
            .split_whitespace()
            .rev()
            .filter_map(|w| w.strip_prefix("AGENT_WEB_ADDR="))
            .filter_map(|a| a.rsplit_once(':').map(|(_, p)| p))
            .find(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
            .map_or_else(|| crate::agent_web::PORT.to_string(), str::to_string)
    }

    fn unit_port() -> String {
        let mut c = Command::new("systemctl");
        c.args(["--user", "show", UNIT, "-p", "Environment", "--value"])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let env =
            fleet_base::output(&mut c).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        port(&env.unwrap_or_default())
    }

    fn ready(port: &str) -> bool {
        let mut c = Command::new("curl");
        c.args([
            "-fsS",
            "-o",
            "/dev/null",
            "--max-time",
            "5",
            "--retry",
            READY_SECS,
        ])
        .args([
            "--retry-delay",
            "1",
            "--retry-max-time",
            READY_SECS,
            "--retry-connrefused",
        ])
        .arg(format!("http://127.0.0.1:{port}/healthz"))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
        fleet_base::status(&mut c).is_ok_and(|s| s.success())
    }

    /// One pass's summary and its exit: 0 under budget, 1 over it, 2 it could not run.
    pub(super) fn pass(name: &str, budget: u64, s: &Shot) -> (String, i32) {
        if s.rc == 0 {
            (
                format!("{name} under {budget} ms, slowest {}", s.slowest),
                0,
            )
        } else if !s.over.is_empty() {
            (format!("{name} over {budget} ms: {}", s.over), 1)
        } else {
            (format!("{name} pass could not run: {}", s.last), 2)
        }
    }

    fn die(msg: &str) -> i32 {
        println!("agent-web deploy check: {msg}");
        2
    }

    pub fn run(_args: &[String]) -> i32 {
        let local = fleet_base::checkout::local().ok();
        let Some(tmp) = TempDir::new("agent-web-deploy-check") else {
            return die("cannot make a temp dir in /tmp");
        };
        let conf = conf_path(local.as_deref());
        let Ok(text) = std::fs::read_to_string(&conf) else {
            return die(&format!("cannot read {}", conf.display()));
        };
        let (Some(cold), Some(warm)) = (budgets(&text).cold, budgets(&text).warm) else {
            return die(&format!(
                "{} sets no numeric COLD_MS and WARM_MS",
                conf.display()
            ));
        };
        let port = unit_port();
        if !ready(&port) {
            return die(&format!(
                "agent-web did not answer http://127.0.0.1:{port}/healthz within {READY_SECS}s of its restart"
            ));
        }
        let (mut rc, mut summary) = (0, Vec::new());
        for (name, budget) in [("cold", cold), ("warm", warm)] {
            let s = shot(local.as_deref(), budget, None, &tmp.0);
            if !s.out.is_empty() {
                println!("{}", s.out);
            }
            let (line, r) = pass(name, budget, &s);
            // A pass that could not run outranks one over budget: part of the site was never timed.
            rc = rc.max(r);
            summary.push(line);
        }
        println!("agent-web deploy check: {}", summary.join("; "));
        rc
    }
}

pub mod seat {
    use super::*;

    /// The window of 0 failed web commands the plan's done-when names.
    const SEAT_HOURS: i64 = 24; // mechanism: the window the plan's done-when names
    /// Sentinel's probes have no limit of their own.
    const SHOT_SECS: u64 = 600; // mechanism: a guard on a browser run that never ends

    /// The web commands that failed or were refused at or after `since`: one
    /// `<MM-DD HH:MM> <action> <target> <outcome>` line each; Err for a log that is not one JSON
    /// entry a line.
    pub(super) fn failed(log: &str, since: i64) -> Result<Vec<String>, ()> {
        let mut out = Vec::new();
        for line in log.lines().filter(|l| !l.trim().is_empty()) {
            let e = json::parse(line).ok_or(())?;
            let at = e.at("at").as_f64().unwrap_or(0.0) as i64;
            if e.str_at("via") != "web" || at < since || e.at("outcome").as_str() == Some("ok") {
                continue;
            }
            let when = fleet_base::clock::local_minute(at)[5..].replace('T', " ");
            let target = e.at("target").as_str().unwrap_or_default();
            out.push(format!(
                "{when} {} {target} {}",
                e.at("action").text(),
                e.at("outcome").text()
            ));
        }
        Ok(out)
    }

    fn audit_log() -> Option<PathBuf> {
        env_set("AGENT_AUDIT_LOG").map(PathBuf::from).or_else(|| {
            agent_core::store::dir("audit")
                .ok()
                .map(|d| d.join("actions.jsonl"))
        })
    }

    fn tabs(local: Option<&Path>, unread: &mut Vec<String>, reasons: &mut Vec<String>) {
        let conf = conf_path(local);
        let Some(warm) = std::fs::read_to_string(&conf)
            .ok()
            .and_then(|t| budgets(&t).warm)
        else {
            unread.push(format!("no numeric WARM_MS in {}", conf.display()));
            return;
        };
        let Some(tmp) = TempDir::new("agent-web-seat") else {
            unread.push("cannot make a temp dir in /tmp".into());
            return;
        };
        let s = shot(local, warm, Some(SHOT_SECS), &tmp.0);
        let n = s.timed_count();
        if s.rc == 0 && n > 0 {
            println!("tabs: {n} under {warm} ms, slowest {}", s.slowest);
        } else if s.rc == 1 && !s.over.is_empty() {
            println!("tabs: {n} timed, over {warm} ms: {}", s.over);
            reasons.push(format!("tabs over {warm} ms: {}", s.over));
        } else if s.rc == 124 {
            unread.push(format!("agent-web-shot ran past {SHOT_SECS}s"));
        } else {
            unread.push(format!("agent-web-shot exit {}: {}", s.rc, s.last));
        }
    }

    fn commands(now: i64, unread: &mut Vec<String>, reasons: &mut Vec<String>) {
        let log = audit_log();
        let Some(text) = log.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) else {
            let shown = log.map_or_else(|| "actions.jsonl".into(), |p| p.display().to_string());
            unread.push(format!("no audit log at {shown}"));
            return;
        };
        let mut since = now - SEAT_HOURS * 3600;
        let mut window = format!("in {SEAT_HOURS}h");
        let mark = env_set("SENTINEL_SINCE").filter(|s| s.bytes().all(|c| c.is_ascii_digit()));
        if let Some(m) = mark
            .and_then(|m| m.parse::<i64>().ok())
            .filter(|m| *m > since)
        {
            since = m;
            let at = fleet_base::clock::local_minute(m)[5..].replace('T', " ");
            window = format!("since the fix at {at}");
        }
        let Ok(failed) = failed(&text, since) else {
            unread.push(format!(
                "{} is not one JSON entry a line",
                log.unwrap().display()
            ));
            return;
        };
        let nf = failed.len();
        println!("commands: {nf} web commands failed or refused {window}");
        if let Some(newest) = failed.last() {
            for f in &failed {
                println!("  {}", json::head(f, 198));
            }
            reasons.push(format!(
                "{nf} web commands failed {window}, newest: {}",
                json::head(newest, 120)
            ));
        }
    }

    pub fn run(_args: &[String]) -> i32 {
        let local = fleet_base::checkout::local().ok();
        let (mut unread, mut reasons) = (Vec::new(), Vec::new());
        tabs(local.as_deref(), &mut unread, &mut reasons);
        commands(fleet_base::clock::now(), &mut unread, &mut reasons);
        // A trip outranks an unread: what was read is a fault on its own.
        if !reasons.is_empty() {
            println!("reason: {}", reasons.join("; "));
            return 1;
        }
        if !unread.is_empty() {
            println!("unreadable: {}", unread.join("; "));
            return 2;
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_conf_budgets_are_whole_numbers_and_nothing_else() {
        let b = budgets("# a comment\nCOLD_MS=1300\nWARM_MS=3100\n");
        assert_eq!(
            b,
            Budgets {
                cold: Some(1300),
                warm: Some(3100)
            }
        );
        assert_eq!(budgets("COLD_MS=\nWARM_MS=3e2\n"), Budgets::default());
    }

    #[test]
    fn a_run_names_its_slowest_tab_and_the_tabs_over_budget() {
        let s = Shot::read(
            "640 agents.example #infra\n180 agents.example #home\n",
            "agent-web-shot: over 300 ms: agents.example #infra 412 ms\nfirefox: a late line\n",
            1,
            300,
        );
        assert_eq!(s.slowest, "agents.example #infra 640 ms");
        assert_eq!(s.over, "agents.example #infra 412 ms");
        assert_eq!(s.last, "firefox: a late line");
        assert_eq!(s.timed_count(), 2);
        // Negative control: an over line for another budget is not this run's.
        assert_eq!(
            Shot::read("", "agent-web-shot: over 1000 ms: x 2 ms", 1, 300).over,
            ""
        );
    }

    #[test]
    fn the_port_is_the_units_address_alone_else_the_default() {
        assert_eq!(
            deploy::port("PATH=/usr/bin AGENT_WEB_ADDR=0.0.0.0:8791 AGENT_WEB_HA_TOKEN=s"),
            "8791"
        );
        assert_eq!(deploy::port("PATH=/usr/bin AGENT_WEB_HA_TOKEN=s"), "8790");
    }

    #[test]
    fn a_pass_that_could_not_run_reads_apart_from_one_over_budget() {
        let over = Shot {
            rc: 1,
            over: "x 412 ms".into(),
            ..Shot::default()
        };
        assert_eq!(
            deploy::pass("warm", 300, &over),
            ("warm over 300 ms: x 412 ms".into(), 1)
        );
        let broke = Shot {
            rc: 1,
            last: "no key".into(),
            ..Shot::default()
        };
        assert_eq!(
            deploy::pass("cold", 1000, &broke),
            ("cold pass could not run: no key".into(), 2)
        );
    }

    #[test]
    fn only_web_commands_not_ok_in_the_window_count() {
        let log = concat!(
            r#"{"at":100,"action":"queue.bumped","target":"a","outcome":"ok","via":"web"}"#,
            "\n",
            r#"{"at":100,"action":"item.returned","target":"b","outcome":"failed: no","via":"cli"}"#,
            "\n",
            r#"{"at":10,"action":"item.returned","target":"c","outcome":"failed: old","via":"web"}"#,
            "\n",
            r#"{"at":100,"action":"write.refused","target":"/api/x","outcome":"failed: origin","via":"web"}"#,
            "\n"
        );
        let f = seat::failed(log, 50).unwrap();
        assert_eq!(f.len(), 1);
        assert!(
            f[0].ends_with(" write.refused /api/x failed: origin"),
            "{}",
            f[0]
        );
        assert!(seat::failed("not json\n", 0).is_err());
    }
}
