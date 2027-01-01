//! gh-run-wait [--started] [--attempt <n>] <run-id> [label]: wait for one Actions run to finish, print
//! its result, exit by its conclusion. Another repo: GH_REPO=<owner>/<repo> gh-run-wait <run-id>.
//! --started waits only until the run leaves the queue (a runner took its first job, or it is done) and
//! exits 0 then, whatever its result, so a caller can bound the run apart from its wait for a runner
//! (release-cut, ar-8613). --attempt <n>, for a wait after `gh run rerun`: GitHub can still answer with
//! the attempt before, completed, for some seconds after it took the rerun, so a read below attempt <n>
//! counts as still queued, never as the result. <n> is one more than the attempt read before the rerun:
//! read after it, nothing tells the old attempt from the new one (run 51139315297, ar-11432). GitHub only.
//!
//! The forge is the one the repo lands on, as agent-land picks it (agent-core forge_remote): a checkout
//! that lands on Forgejo, or GH_REPO in gh's HOST/OWNER/REPO form on a listed host, is read from
//! Forgejo's API, where <run-id> is the number in the run's page URL (.../actions/runs/<N>) or the run's
//! own id from the API; else gh reads GitHub. gh sees only a Forgejo repo's GitHub mirror, which runs
//! nothing (forgejo plan P5, ar-1815). A bare OWNER/REPO in GH_REPO is GitHub's by gh's own form.
//!
//! A run expected under 10 minutes: run it in the foreground with `timeout: 600000`. Longer or unknown:
//! start it with run_in_background and act on its completion notice. agent-panel's time-use.conf names
//! it as a gate, so fleet-sessions reads the wait as CI. A PR's checks: agent-land waits on those itself.
//!
//! Why it polls: nothing a process can block on tells it a run finished (a workflow_run webhook needs a
//! public endpoint), and `gh run watch` is denied by block-poll.py for reading the API every 3s. Each
//! `gh run view` spends one call from the actions REST bucket (fleet-assess gh_budget), so the cadence
//! is slow: one read a minute, then a fifth of the time waited, up to five minutes (gh_wrap::poll_gap).
//!
//! Exit: 0 success, neutral or skipped (with --started: the run started); 1 any other conclusion; 2
//! usage; 3 FIRST_READS reads failed before a good one (wrong repo or id, auth) or MAX_ERRORS later
//! reads failed in a row; 4 still open after MAX_SECS; 75 the gh wrapper deferred a read (the GitHub
//! App's budget is spent), so the caller waits for its reset instead of spending reads on refusals
//! (ar-7445).

use agent_core::digits;
use agent_core::forge::api::{Client, Curl};
use agent_core::forge::remote::{self, Hosts, NotForgejo};
use std::process::{Command, Stdio};

const MAX_SECS: u64 = 12 * 3600; // limit(cost): guard, not a cadence: a run still open after 12h is not worth a session's wait
const MAX_ERRORS: u32 = 15; // limit(fact): consecutive failed reads after a good one (network, rate limit): at least 15 min of outage
const FIRST_READS: u32 = 3; // mechanism: a run `gh workflow run` just started can 404 for seconds; a wrong id still fails in 2 min

const USAGE: &str = "usage: [GH_REPO=<owner>/<repo>|<host>/<owner>/<repo>] gh-run-wait [--started] [--attempt <n>: after gh run rerun] <run-id: a run page number or API id> [label]";

fn die(code: i32, msg: &str) -> i32 {
    eprintln!("gh-run-wait: {msg}");
    code
}

/// A Forgejo run's own status is its result once it is done, so it reads as completed with it.
fn fj_line(run: &fleet_base::json::Value) -> String {
    let status = run.at("status").text();
    let url = run.at("html_url").text();
    match status.as_str() {
        "success" | "failure" | "cancelled" | "skipped" => format!("completed {url} {status}"),
        _ => format!("{status} {url} "),
    }
}

/// A run's id as a JSON number, for the check that a reply is for the run asked.
fn is_run(v: &fleet_base::json::Value, key: &str, id: f64) -> bool {
    v.get(key).and_then(|n| n.as_f64()) == Some(id)
}

struct Forgejo {
    repo: String,
    client: Client<Curl>,
    /// Which reading answered first, the page number (`index`) or the API id (`id`), pinned so a
    /// repo that grows to that number later cannot move the wait to another run.
    mode: &'static str,
}

impl Forgejo {
    /// One authed GET: the body on success; on an HTTP error its reason on stderr and None.
    fn get(&mut self, path: &str) -> Option<String> {
        let r = self.client.get(&self.repo, path, &[]);
        eprint!("{}", String::from_utf8_lossy(&r.err));
        (r.rc == 0).then(|| String::from_utf8_lossy(&r.body).into_owned())
    }

    /// `<status> <url> <conclusion>` of run `id`, read by its page number, else by its API id.
    fn read(&mut self, id: &str) -> Option<String> {
        let n: f64 = id.parse().ok()?;
        if self.mode != "id" {
            // a failed read is not "no such run"
            let list = fleet_base::json::parse(
                &self.get(&format!("actions/runs?run_number={id}&limit=1"))?,
            )?;
            let first = list.at("workflow_runs").items().first();
            if let Some(run) = first.filter(|r| is_run(r, "index_in_repo", n)) {
                self.mode = "index";
                return Some(fj_line(run));
            }
            // Only a list that answered, with no run of that number, can mean the number is an id.
            if !matches!(list.at("workflow_runs"), fleet_base::json::Value::Arr(_)) {
                return None;
            }
        }
        if self.mode == "index" {
            return None;
        }
        let run = fleet_base::json::parse(&self.get(&format!("actions/runs/{id}"))?)?;
        if !is_run(&run, "id", n) {
            return None;
        }
        self.mode = "id";
        let line = fj_line(&run);
        let url = line.split(' ').nth(1).unwrap_or("");
        let page = url.rsplit('/').next().unwrap_or("");
        eprintln!("gh-run-wait: {id} is no run's page number here, so it is read as the run's API id (its page is {page})");
        Some(line)
    }
}

/// A read's answer: the line, a failed read, or the gh wrapper's deferral (exit 75).
enum Read {
    Line(String),
    Failed,
    Deferred,
}

/// GitHub's read through gh: an attempt before the one asked for reads as requested, a queued status,
/// with that attempt and its status (never its conclusion, which is not the answer) in the
/// conclusion's place.
fn gh_read(id: &str, attempt: u64) -> Read {
    let jq = format!(
        r#"if (.attempt // 1) < {attempt} then "requested \(.url) attempt \(.attempt // 1), \(.status)" else "\(.status) \(.url) \(.conclusion)" end"#
    );
    let mut cmd = Command::new("gh");
    cmd.args([
        "run",
        "view",
        id,
        "--json",
        "attempt,status,conclusion,url",
        "--jq",
        &jq,
    ])
    .stdin(Stdio::inherit())
    .stderr(Stdio::inherit());
    match fleet_base::output(&mut cmd) {
        Ok(o) if o.status.success() => Read::Line(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(o) if fleet_base::rc_of(o.status) == fleet_base::EX_TEMPFAIL => Read::Deferred,
        _ => Read::Failed,
    }
}

/// The seconds the caller already spent, as bash took them from an exported SECONDS.
fn seconds_before() -> u64 {
    fleet_base::var("SECONDS").parse().unwrap_or(0)
}

/// The wait between reads, through gh's one sleep (its `GH_SLEEP` seam logs the cadence in a test). Why a
/// sleep at all: no event says a run finished (module doc).
fn pause(secs: u64) {
    crate::gh_wrap::pause(secs as i64);
}

/// The command line: the run id, its label, and the two flags.
struct Opts {
    id: String,
    label: String,
    started: bool,
    attempt: u64,
}

/// Flags go before or after the id, as gh takes them: one read as the label would be ignored unseen.
fn opts(argv: &[String]) -> Result<Opts, i32> {
    let (mut started, mut attempt, mut args) = (false, 1u64, Vec::<String>::new());
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        match a.as_str() {
            "--started" => started = true,
            "--attempt" => {
                let n = argv.get(i + 1).map(String::as_str).unwrap_or("");
                if !digits(n) || n.starts_with('0') {
                    return Err(die(
                        2,
                        &format!("--attempt takes the attempt's number, got '{n}'"),
                    ));
                }
                attempt = n.parse().unwrap_or(u64::MAX);
                i += 1;
            }
            "-h" | "--help" => {
                args.clear();
                break;
            }
            s if s.starts_with('-') => return Err(die(2, &format!("unknown option '{s}'"))),
            _ => args.push(a.clone()),
        }
        i += 1;
    }
    let Some(id) = args.first().filter(|a| !a.is_empty()).cloned() else {
        eprintln!("{USAGE}");
        return Err(2);
    };
    if !digits(&id) {
        return Err(die(2, &format!("run id must be a number, got '{id}'")));
    }
    let label = args.get(1).cloned().unwrap_or_else(|| format!("run {id}"));
    Ok(Opts {
        id,
        label,
        started,
        attempt,
    })
}

/// The Forgejo repo the run is read on, or None for GitHub: a HOST/OWNER/REPO on a listed Forgejo host is read
/// there, any other GH_REPO is gh's, and with none the checkout's remote decides.
fn forgejo_for(attempt: u64) -> Result<Option<Forgejo>, i32> {
    let gh_repo = fleet_base::var("GH_REPO");
    let hosts = Hosts::from_env();
    let mut fj_repo = String::new();
    if gh_repo.matches('/').count() >= 2 {
        if hosts.listed(gh_repo.split('/').next().unwrap_or("")) {
            fj_repo = gh_repo;
        }
    } else if gh_repo.is_empty() {
        let pwd = std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        match remote::forge_remote(&pwd, &hosts, &remote::state_dir()) {
            Ok((_, r)) => fj_repo = r,
            Err(NotForgejo::GitHub) => {}
            Err(NotForgejo::Unlisted) => return Err(die(3, "this checkout lands on Forgejo but has no remote on a Forgejo host; set GH_REPO=<host>/<owner>/<repo>")),
        }
    }
    if fj_repo.is_empty() {
        return Ok(None);
    }
    if attempt != 1 {
        return Err(die(
            2,
            &format!("--attempt reads GitHub's run attempts, and {fj_repo} is on Forgejo"),
        ));
    }
    match crate::forge::client_for(&fj_repo, "") {
        Ok(client) => Ok(Some(Forgejo {
            repo: fj_repo,
            client,
            mode: "",
        })),
        Err(f) => Err(die(3, f.err.trim_end())),
    }
}

/// What the wait has read so far.
struct Seen {
    errors: u32,
    status: String,
    read_ok: bool,
    old: String,
}

/// One good read's line, `<status> <url> <conclusion>`: Some(exit) when the wait is over.
fn on_line(o: &Opts, from: &str, seen: &mut Seen, out: &str) -> Option<i32> {
    let (id, label) = (&o.id, &o.label);
    seen.errors = 0;
    seen.read_ok = true;
    // an open run's conclusion is "", so it goes last
    let line = out.trim_matches(|c| c == ' ' || c == '\t' || c == '\n');
    let mut parts = line.splitn(3, [' ', '\t']);
    seen.status = parts.next().unwrap_or("").to_string();
    let url = parts.next().unwrap_or("");
    let conclusion = parts.next().unwrap_or("").trim_start();
    let status = seen.status.as_str();
    // Say once which attempt is there, so a wrong --attempt or a rerun GitHub refused shows before the guard.
    if status == "requested" && !conclusion.is_empty() {
        if seen.old.is_empty() {
            println!("{label}: run {id} is still at {conclusion}; waiting for{from}");
        }
        seen.old = conclusion.to_string();
    } else {
        seen.old.clear();
    }
    // Still queued: GitHub's queued, waiting, pending and requested, Forgejo's waiting and blocked. Any
    // other status has started, so one the forge adds starts the caller's budget, not an endless queue.
    let queued = matches!(
        status,
        "queued" | "waiting" | "pending" | "requested" | "blocked"
    );
    if o.started && !queued {
        println!("{label}: run {id} started ({status}) {url}");
        return Some(0);
    }
    if status == "completed" {
        println!("{label}: run {id} {conclusion} {url}");
        return Some(i32::from(!matches!(
            conclusion,
            "success" | "neutral" | "skipped"
        )));
    }
    None
}

/// A failed read: Some(exit) once too many failed, before the first good read or in a row after one.
fn on_failed(id: &str, seen: &mut Seen) -> Option<i32> {
    seen.errors += 1;
    if !seen.read_ok && seen.errors >= FIRST_READS {
        return Some(die(3, &format!("cannot read run {id} (the forge's error above; another repo, or a GitHub run of a Forgejo checkout, needs GH_REPO=<owner>/<repo>; a Forgejo repo's HOST/OWNER/REPO; the run id is its page number or API id)")));
    }
    if seen.errors >= MAX_ERRORS {
        return Some(die(
            3,
            &format!("{MAX_ERRORS} reads of run {id} failed in a row (the forge's errors above)"),
        ));
    }
    None
}

pub fn main(argv: &[String]) -> i32 {
    let o = match opts(argv) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    let mut forgejo = match forgejo_for(o.attempt) {
        Ok(f) => f,
        Err(rc) => return rc,
    };
    let (id, attempt) = (&o.id, o.attempt);
    let from = if attempt == 1 {
        String::new()
    } else {
        format!(" attempt {attempt}")
    };
    let to_start = if o.started { " to start" } else { "" };
    println!(
        "{}: waiting on run {id}{from}{to_start}, one read a minute, slower as the wait grows (up to one per 5 min)",
        o.label
    );
    let clock = std::time::Instant::now();
    let before = seconds_before();
    let mut seen = Seen {
        errors: 0,
        status: "unread".to_string(),
        read_ok: false,
        old: String::new(),
    };
    loop {
        let read = match forgejo.as_mut() {
            Some(f) => f.read(id).map_or(Read::Failed, Read::Line),
            None => gh_read(id, attempt),
        };
        let end = match read {
            Read::Line(out) => on_line(&o, &from, &mut seen, &out),
            Read::Deferred => Some(die(
                fleet_base::EX_TEMPFAIL,
                &format!("gh deferred the read of run {id} (exit 75, its message above)"),
            )),
            Read::Failed => on_failed(id, &mut seen),
        };
        if let Some(rc) = end {
            return rc;
        }
        if before + clock.elapsed().as_secs() >= MAX_SECS {
            let at = if seen.old.is_empty() {
                String::new()
            } else {
                format!(" (the run is at {})", seen.old)
            };
            let hours = MAX_SECS / 3600;
            return die(
                4,
                &format!("run {id}{from} still {} after {hours}h{at}", seen.status),
            );
        }
        pause(crate::gh_wrap::poll_gap(clock.elapsed().as_secs()));
    }
}
