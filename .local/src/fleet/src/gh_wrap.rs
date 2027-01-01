//! gh: the fleet's gh. Read-only calls go out on the GitHub App's installation token (gh-app),
//! everything else on the human's token, and every call is logged for attribution.
//! Why: every agent account is the same GitHub user, so all of them spend one 5000/h REST budget;
//! it ran out at 22:36 and 04:36 PST 2026-11-10 and every push, merge and probe failed with it.
//!
//! Routed: run list|view|download, pr list|view with --json, pr checks|diff, issue list|view with
//! --json, workflow list|view, release list|view|download, and `gh api` GETs under repos/<owner>/,
//! when the repo's owner is known (-R, GH_REPO, the api path, or a lone github.com origin). Not
//! routed: writes, @me, --watch, graphql, a caller that set GH_TOKEN, or no App configured.
//! A read the App's token is refused for (a permission gap: 401, 403, not accessible) reruns on the user's.
//! A read the App's budget refuses never does by default: the human's 5000/h is not the App's overflow (it
//! drained that bucket on 2026-12-08 PST). The App's reset goes in GH_CALLS_DIR/app-spent-<owner>-<core|graphql>
//! (after a secondary limit, which has no reset, a back-off that doubles while the App keeps refusing), and
//! until then a read for that owner and bucket skips the App; only the human at a terminal (stdin and
//! stdout, as [`defer_read`]) and a GH_RESERVE_CALLERS caller run it on the user's token, any other exits 75
//! (bucket deferred:app) and says when the App's budget returns. A caller that sets GH_APP_WAIT_UNTIL waits out
//! a back-off or a spent budget that ends by then and reads on the App again ([`Gh::app_wait`]).
//!
//! Log: GH_CALLS_DIR/<day>.tsv, epoch, bucket (user | app:<owner> | user:app-error | user:app-denied |
//! deferred:app | user:deferred | env), rc, caller script, $AGENT_QUEUE_ITEM, the command with values
//! redacted, and last the GH_RESERVE_CALLERS ancestor that let the read through under the reserve ('-'
//! when no reserve check ran or none granted, so a deferred row and an above-reserve row both read '-':
//! tell them apart by bucket; rows before ar-3009 have 6 columns). fleet-assess gh_callers reads it.
//! Kept 7 days, readable by you only.
//!
//! Budget: every account spends the user's one REST budget, so the wrapper keeps one shared reading of
//! it (GH_CALLS_DIR/budget, from the free rate_limit call, at most GH_BUDGET_STALE_S old) and, below
//! GH_BUDGET_RESERVE calls left, refuses every read (exit 75, bucket user:deferred) but the human's at
//! a terminal and one with a GH_RESERVE_CALLERS program above it, so gates, agent-land and the night
//! keep what is left. Writes never wait.
//!
//! Retry: a read ([`is_read`]; not a download, --log or --watch) whose stdout is not a terminal is
//! buffered and run again, up to GH_RETRY_TRIES runs in all, when it fails with HTTP 5xx or a network
//! error on stderr, waiting GH_RETRY_BASE_S seconds and doubling up to GH_RETRY_CAP_S (api-clients.md).
//! A write is never retried: a 5xx does not say whether it landed. gh does not print the response
//! headers on an error, so a Retry-After cannot be honored here.
//!
//! Rate limit: the same read that fails on a rate limit (GH_RATE_ERR) waits instead, up to GH_RATE_TRIES
//! runs in all (ar-6683: split gate's `gh search prs` failed 20 land runs on a spent GraphQL budget,
//! 2026-11-27). A secondary limit or a 429 waits GH_RATE_PAUSE_S, doubling up to GH_RATE_WAIT_CAP_S, as
//! GitHub asks when it sends no Retry-After. A human at a terminal (stdin) never waits. A spent primary
//! bucket waits until the reset the free rate_limit probe reads for that token, plus up to
//! GH_RATE_JITTER_S so the waiters do not all fire at once, but only under a GH_RESERVE_CALLERS program
//! and only when that reset is at most GH_RATE_WAIT_CAP_S away: any other read fails as before, and says why.
//!
//! Pace: a queue item's App reads go at once up to APP_PACE_BURST, then one per APP_PACE_S, in every process
//! it runs ([`Gh::pace_app`], GH_CALLS_DIR/app-pace), so one agent's loop cannot spend the installation's secondary
//! limit for the fleet (ar-13106).
//!
//! Run logs: a `run view --log` or `--log-failed` gets a private XDG_CACHE_HOME, so gh's run-log zip
//! cache, which one interrupted write poisons, is never shared (ar-3387).
//!
//! The real gh's output is held in memory, never in a temp file, so a caller's timeout that kills this
//! mid-call leaves nothing behind but a run-log cache. Docs: docs/operations/github-app.md.

use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fleet_base::clock::now;
use fleet_base::ere::{Ere, Grep};

/// gh's stderr on a 5xx, on an empty or cut-off reply, or on a request that got no reply for a
/// transient cause: Go's `Get "https://...": <cause>` (a timeout, a reset, a refused or dropped
/// connection, DNS) and gh's own line for a failed DNS lookup. A certificate or proxy error is not
/// transient and fails at once.
const RETRY_ERR: &str = r#"HTTP 5[0-9][0-9]|unexpected end of JSON input|^(gh: )?[A-Z][a-z]+ "https?://[^"]*": .*(timeout|connection reset|connection refused|broken pipe|EOF|no such host|server misbehaving|GOAWAY)|^(gh: )?error connecting to "#;
/// gh's stderr on a rate limit.
const RATE_ERR: &str = "API rate limit (already )?exceeded|secondary rate limit|HTTP 429";
/// A spent primary budget, not a secondary limit.
const PRIMARY_ERR: &str = "API rate limit (already )?exceeded";
/// A refused App token: uninstalled, revoked, a missing permission.
const DENIED_ERR: &str = "HTTP 40[13]|Bad credentials|not accessible by integration";
/// The programs whose reads spend the reserve: a gate, a merge, the night. A read with one of them
/// anywhere above it (through timeout, bash -c or xargs) goes through; every other read waits. A list
/// of who waits let each new script spend the reserve: ci-cost.py took it to 14 on 2026-11-17.
const RESERVE_CALLERS: &str = "agent-land gh-run-wait night.sh agentctl-playground-night";
/// Line 2 of every bash copy of this wrapper opened so: an old copy on PATH is told by it.
const BASH_MARK: &[u8] = b"# gh - the fleet's gh:";
/// An interpreter, whose script is the program [`prog_of`] names.
const INTERPRETER: &str = "^(ba|z|da|k)?sh$|^python[0-9.]*$|^perl$|^node$|^env$";
/// How far up the process tree [`Gh::reserve_caller`] looks.
const MAX_HOPS: usize = 64; // limit(fact): deeper than any real chain, a bound on a loop in /proc

/// The tunables, each an env var with its default (`${X:=default}`: empty is unset).
struct Knobs {
    budget_stale_s: i64, // age of the shared reading before one rate_limit call renews it
    retry_tries: i64, // runs of a read that keeps failing with a 5xx or a network error; 1 turns the retry off
    retry_err: String,
    retry_base_s: i64, // seconds before the first rerun, whole seconds
    retry_cap_s: i64,  // the longest single wait
    rate_err: String,
    rate_tries: i64, // runs of a read that keeps hitting a rate limit; 1 turns the wait off
    rate_pause_s: i64, // the first wait on a secondary limit or a 429 (GitHub: at least a minute)
    rate_wait_cap_s: i64, // the furthest reset of a spent primary bucket a reserve caller waits for
    rate_jitter_s: i64, // up to this many seconds past that reset, so the waiters spread out
    reserve_callers: String,
}

impl Knobs {
    fn from_env() -> Knobs {
        Knobs {
            budget_stale_s: crate::env_i64("GH_BUDGET_STALE_S", 30),
            retry_tries: crate::env_i64("GH_RETRY_TRIES", 4),
            retry_err: crate::var_or("GH_RETRY_ERR", RETRY_ERR),
            retry_base_s: crate::env_i64("GH_RETRY_BASE_S", 2),
            retry_cap_s: crate::env_i64("GH_RETRY_CAP_S", 10),
            rate_err: crate::var_or("GH_RATE_ERR", RATE_ERR),
            rate_tries: crate::env_i64("GH_RATE_TRIES", 3),
            rate_pause_s: crate::env_i64("GH_RATE_PAUSE_S", 60),
            rate_wait_cap_s: crate::env_i64("GH_RATE_WAIT_CAP_S", 3600),
            rate_jitter_s: crate::env_i64("GH_RATE_JITTER_S", 20),
            reserve_callers: crate::var_or("GH_RESERVE_CALLERS", RESERVE_CALLERS),
        }
    }
}

/// A number below `n + 1`, for jitter: no two waiters draw the same one.
fn below(n: i64) -> i64 {
    use std::hash::{BuildHasher, Hasher};
    let h = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (h % (n.max(0) as u64 + 1)) as i64
}

fn has(pat: &str, text: &[u8]) -> bool {
    Grep::new(pat.as_bytes()).any(text)
}

fn contains(text: &[u8], what: &str) -> bool {
    text.windows(what.len()).any(|w| w == what.as_bytes())
}

/// Wait `s` seconds: the one sleep of gh and gh-run-wait. `GH_SLEEP` is a test's program run with them in its
/// place, so a suite reads the waits without spending them (agent-land's `AGENT_LAND_SLEEP` is the same seam).
pub(crate) fn pause(s: i64) {
    match fleet_base::var("GH_SLEEP") {
        stand_in if stand_in.is_empty() => {
            std::thread::sleep(std::time::Duration::from_secs(s.max(0) as u64))
        }
        stand_in => {
            let _ = fleet_base::status(Command::new(stand_in).arg(s.to_string()));
        }
    }
}

/// This binary, canonical, and its bytes once read: how a copy of it on PATH is told.
struct Me {
    path: Option<PathBuf>,
    bytes: std::cell::OnceCell<Option<Vec<u8>>>,
}

impl Me {
    fn new() -> Me {
        Me {
            path: fleet_base::checkout::own_exe().ok(),
            bytes: std::cell::OnceCell::new(),
        }
    }

    /// `p` is this wrapper or a copy of it: never the real gh. A worktree's .local/bin ahead of
    /// ~/.local/bin put two copies on PATH: each took the other for the real gh and, with GH_WRAPPED
    /// set, exec'd it, at 100% CPU (ar-4949). A copy is this binary (by path or by its bytes), a
    /// build of it in any checkout's target dir, or a bash copy from before the port (its line 2).
    fn copy(&self, p: &Path) -> bool {
        let mut head = [0u8; 256];
        let n = std::fs::File::open(p)
            .and_then(|mut f| f.read(&mut head))
            .unwrap_or(0);
        if head[..n]
            .split(|c| *c == b'\n')
            .any(|l| l.starts_with(BASH_MARK))
        {
            return true;
        }
        let Ok(canon) = p.canonicalize() else {
            return false;
        };
        if self.path.as_deref() == Some(canon.as_path()) {
            return true;
        }
        let mut up = canon.ancestors().skip(1).filter_map(|a| a.file_name());
        if canon.file_name().is_some_and(|f| f == "gh")
            && up.next().is_some_and(|d| d == "release" || d == "debug")
            && up.next().is_some_and(|d| d == "target")
        {
            return true;
        }
        self.same_bytes(&canon)
    }

    /// `other` holds this binary's bytes. Sizes come from metadata first: real_gh asks this of every
    /// PATH candidate (/usr/bin/gh) on every call, and the front is ~17 MB, so its bytes are read
    /// only on a size match.
    fn same_bytes(&self, other: &Path) -> bool {
        let Some(me) = self.path.as_deref() else {
            return false;
        };
        match (std::fs::metadata(me), std::fs::metadata(other)) {
            (Ok(a), Ok(b)) if a.len() == b.len() => {}
            _ => return false,
        }
        let mine = self.bytes.get_or_init(|| std::fs::read(me).ok());
        mine.as_ref()
            .is_some_and(|b| std::fs::read(other).is_ok_and(|o| &o == b))
    }

    fn refuse(&self, real: &str) {
        if self.copy(Path::new(real)) {
            eprintln!("gh: GH_REAL ({real}) is a copy of this wrapper, not gh");
            std::process::exit(127);
        }
    }
}

/// The account's home from the passwd database, as `getent passwd $(id -un)` reads it.
fn account_home() -> String {
    let (_, user) = fleet_base::code_and_out(Command::new("id").arg("-un").stderr(Stdio::null()));
    let (_, row) = fleet_base::code_and_out(
        Command::new("getent")
            .args(["passwd", user.trim()])
            .stderr(Stdio::null()),
    );
    row.lines()
        .next()
        .unwrap_or("")
        .split(':')
        .nth(5)
        .unwrap_or("")
        .to_string()
}

fn canon(p: &str) -> PathBuf {
    let p = Path::new(p);
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// The owner of `[host/]owner/repo` or its URL, when the host is github.com.
fn owner_of(r: &str) -> Option<String> {
    let r = r.strip_prefix("https://").unwrap_or(r);
    let r = r.strip_prefix("http://").unwrap_or(r);
    let r = r.strip_prefix("github.com/").unwrap_or(r);
    match r.split_once('/') {
        Some((o, rest)) if !rest.contains('/') => Some(o.to_string()),
        _ => None,
    }
}

/// The owner of this directory's origin, when it is the only GitHub remote and no `gh repo
/// set-default` names another: gh would pick a different repo otherwise.
fn origin_owner() -> Option<String> {
    let (rc, cfg) = fleet_base::code_and_out(
        Command::new("git")
            .args(["config", "--get-regexp", r"^remote\..*\.(url|gh-resolved)$"])
            .stderr(Stdio::null()),
    );
    if rc != 0 {
        return None;
    }
    let lines: Vec<&str> = cfg.lines().collect();
    if lines.iter().filter(|l| l.contains("github.com")).count() != 1 || cfg.contains("gh-resolved")
    {
        return None;
    }
    let url = lines.iter().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next() == Some("remote.origin.url")).then(|| w.next().unwrap_or("").to_string())
    })?;
    let o = Ere::new(r"github\.com[:/]([^/]+)/").group(&url, 1);
    (!o.is_empty()).then_some(o)
}

/// The owner whose installation token this read-only call can use.
/// Whether the call is a kind an App token can answer: a read on github.com, no `@me`, no `--watch`.
fn app_kind(args: &[String]) -> bool {
    if crate::var_or("GH_HOST", "github.com") != "github.com" {
        return false;
    }
    let mut json = false;
    for a in args {
        // --watch: a watch can outlive the token's hour and die with a 401 partway through.
        if a.contains("@me") || a == "--watch" {
            return false;
        }
        json |= a == "--json" || a.starts_with("--json=");
    }
    match (crate::nth(args, 0), crate::nth(args, 1)) {
        ("run", "list" | "view" | "download")
        | ("pr", "checks" | "diff")
        | ("workflow", "list" | "view")
        | ("release", "list" | "view" | "download")
        | ("api", _) => true,
        // the text view reads project fields an App may not see
        ("pr" | "issue", "list" | "view") => json,
        _ => false,
    }
}

/// What the call's flags name: its repo, an api call's path and method, and whether it sends fields.
#[derive(Default)]
struct Named {
    repo: String,
    path: String,
    method: String,
    fields: bool,
}

/// One joined flag (`--repo=x`, `-Rx`, `-Xx`, `-fx`) or positional `a` into `n`; false for a host not github.com.
fn name_one(n: &mut Named, a: &str) -> bool {
    if let Some(v) = a.strip_prefix("--repo=") {
        n.repo = v.into();
    } else if let Some(v) = a.strip_prefix("-R").filter(|v| !v.is_empty()) {
        n.repo = v.into();
    } else if let Some(v) = a.strip_prefix("--method=") {
        n.method = v.into();
    } else if let Some(v) = a.strip_prefix("-X").filter(|v| !v.is_empty()) {
        n.method = v.into();
    } else if ["-f", "-F"].iter().any(|p| a.len() > 2 && a.starts_with(p))
        || ["--field=", "--raw-field=", "--input="]
            .iter()
            .any(|p| a.starts_with(p))
    {
        n.fields = true;
    } else if let Some(v) = a.strip_prefix("--hostname=") {
        return v == "github.com";
    } else if a.starts_with('-') {
    } else if let Some(u) = a
        .strip_prefix("https://github.com/")
        .filter(|u| u.contains('/'))
    {
        // a PR or run URL names its repo
        n.repo = format!("{}/x", u.split('/').next().unwrap_or(""));
    } else if n.path.is_empty() {
        n.path = a.into();
    }
    true
}

/// The call's flags after its verb, read as gh reads them; None for a host not github.com.
fn named(args: &[String], skip: usize) -> Option<Named> {
    let mut n = Named {
        repo: fleet_base::var("GH_REPO"),
        ..Named::default()
    };
    let mut rest = args.iter().skip(skip);
    while let Some(a) = rest.next() {
        let mut next = || rest.next().cloned().unwrap_or_default();
        match a.as_str() {
            "-R" | "--repo" => n.repo = next(),
            "-X" | "--method" => n.method = next(),
            "-f" | "-F" | "--field" | "--raw-field" | "--input" => {
                n.fields = true;
                next();
            }
            "--hostname" => {
                if next() != "github.com" {
                    return None;
                }
            }
            "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview"
            | "--cache" => {
                next();
            }
            _ => {
                if !name_one(&mut n, a) {
                    return None;
                }
            }
        }
    }
    Some(n)
}

/// An api call's repo: Some("") for a GET on `repos/{owner}/`, which gh fills, the path's own, or None for a
/// write or a path outside `repos/`.
fn api_repo(n: &Named) -> Option<String> {
    let method = match n.method.as_str() {
        "" if n.fields => "POST",
        "" => "GET",
        m => m,
    };
    if method.to_uppercase() != "GET" {
        return None;
    }
    let path = n.path.strip_prefix('/').unwrap_or(&n.path);
    if path.starts_with("repos/{owner}/") || path.starts_with("repos/:owner/") {
        // gh fills these from GH_REPO, else the directory
        Some(n.repo.clone())
    } else {
        let r = path.strip_prefix("repos/").filter(|r| r.contains('/'))?;
        Some(format!("{}/x", r.split('/').next().unwrap_or("")))
    }
}

fn route_owner(args: &[String]) -> Option<String> {
    if !app_kind(args) {
        return None;
    }
    let api = crate::nth(args, 0) == "api";
    let n = named(args, if api { 1 } else { 2 })?;
    let repo = if api { api_repo(&n)? } else { n.repo };
    if repo.is_empty() {
        origin_owner()
    } else {
        owner_of(&repo)
    }
}

/// The program of process `pid`, or for an interpreter the script it runs. A `zsh -c '<cmd>'` (an
/// agent's own Bash call) stays zsh: its payload is a command line, not a script.
fn prog_of(pid: u32) -> String {
    let interp = Ere::new(INTERPRETER);
    let mut name = String::new();
    match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(raw) => {
            let mut skip = false;
            let mut words = raw
                .split(|c| *c == 0)
                .map(|w| String::from_utf8_lossy(w).into_owned());
            let base = |a: &str| a.rsplit('/').next().unwrap_or("").to_string();
            // the last word ends in a NUL, so the split's final empty piece is no argument
            let n = raw.iter().filter(|c| **c == 0).count();
            for a in words.by_ref().take(n) {
                if skip {
                    skip = false;
                } else if name.is_empty() {
                    name = base(&a);
                    if !interp.is_match(&name) {
                        break;
                    }
                } else {
                    // bash -o pipefail x.sh, env VAR=1 x: the option's value and an assignment are not the program
                    let b = a.as_bytes();
                    if b.len() == 2
                        && (b[0] == b'-' || b[0] == b'+')
                        && matches!(b[1], b'o' | b'O' | b'W')
                    {
                        skip = true;
                    } else if a.starts_with('-') || assignment(&a) {
                    } else if a.contains(' ') {
                        break;
                    } else {
                        name = base(&a);
                        break;
                    }
                }
            }
        }
        Err(_) => {
            let (_, out) = fleet_base::code_and_out(
                Command::new("ps")
                    .args(["-o", "comm=", "-p", &pid.to_string()])
                    .stderr(Stdio::null()),
            );
            let out = out.trim_end_matches('\n');
            name = out.rsplit('/').next().unwrap_or("").to_string();
        }
    }
    if name.is_empty() {
        "-".into()
    } else {
        name
    }
}

/// `[A-Za-z_]*=*`, as the shell's case pattern reads it.
fn assignment(a: &str) -> bool {
    a.as_bytes()
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && a.contains('=')
}

fn caller() -> String {
    prog_of(std::os::unix::process::parent_id())
}

/// The parent of `pid` as /proc gives it (`procs::ppid_of`); ps where there is no /proc.
fn parent_of(pid: u32) -> Option<u32> {
    let pid = pid.to_string();
    match crate::procs::ppid_of(std::path::Path::new("/proc"), &pid) {
        Some(ppid) => ppid.parse().ok(),
        None => {
            let (_, out) = fleet_base::code_and_out(
                Command::new("ps")
                    .args(["-o", "ppid=", "-p", &pid])
                    .stderr(Stdio::null()),
            );
            out.trim().parse().ok()
        }
    }
}

/// The command line with bodies, fields and headers blanked, and only the subcommand of secret,
/// variable and auth: the log must not keep a secret for a week.
fn redact(args: &[String]) -> String {
    if matches!(crate::nth(args, 0), "secret" | "variable" | "auth") {
        return format!("{} {}", crate::nth(args, 0), crate::nth(args, 1));
    }
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            out.push("_".to_string());
            skip = false;
            continue;
        }
        let w = match a.as_str() {
            "-b" | "--body" | "-f" | "-F" | "--field" | "--raw-field" | "-H" | "--header" => {
                skip = true;
                a.clone()
            }
            _ if ["--body=", "--field=", "--raw-field=", "--header="]
                .iter()
                .any(|p| a.starts_with(p)) =>
            {
                format!("{}=_", a.split('=').next().unwrap_or(""))
            }
            _ if a.len() > 2 && ["-b", "-f", "-F", "-H"].iter().any(|p| a.starts_with(p)) => {
                format!("{}_", &a[..2])
            }
            _ => a.clone(),
        };
        out.push(w);
    }
    out.join(" ")
}

/// The call only reads: the routable reads, `repo view`, `search`, and a GET `gh api`.
fn is_read(args: &[String]) -> bool {
    match (crate::nth(args, 0), crate::nth(args, 1)) {
        ("run", "list" | "view" | "download")
        | ("pr", "list" | "view" | "checks" | "diff")
        | ("issue", "list" | "view")
        | ("workflow", "list" | "view")
        | ("release", "list" | "view" | "download")
        | ("repo", "view")
        | ("search", _) => return true,
        ("api", _) => {}
        _ => return false,
    }
    let (mut method, mut prev) = (String::new(), "");
    for a in &args[1..] {
        if matches!(prev, "-X" | "--method") {
            method = a.clone();
        }
        match a.as_str() {
            "graphql" | "-f" | "-F" | "--field" | "--raw-field" | "--input" => return false,
            _ if a.len() > 2 && (a.starts_with("-f") || a.starts_with("-F")) => return false,
            _ if ["--field=", "--raw-field=", "--input="]
                .iter()
                .any(|p| a.starts_with(p)) =>
            {
                return false
            }
            _ => {
                if let Some(v) = a.strip_prefix("--method=") {
                    method = v.into();
                } else if let Some(v) = a.strip_prefix("-X").filter(|v| !v.is_empty()) {
                    method = v.into();
                }
            }
        }
        prev = a;
    }
    method.is_empty() || method.to_uppercase() == "GET"
}

/// `rm -rf`, its errors dropped.
fn remove(p: &Option<PathBuf>) {
    if let Some(p) = p {
        let _ = std::fs::remove_dir_all(p);
    }
}

/// `text` to `p` by a temp file and a rename, mode 0600.
fn write_private(p: &Path, text: &str) -> std::io::Result<()> {
    agent_core::files::replace_private(p, text.as_bytes())
}

/// The burst of App reads one queue item makes at once before [`Gh::pace_app`] spaces them. measured: App reads per item per
/// minute, 47887 item-minutes of gh-calls 2026-12-28..31, p99 15, p99.9 53; the loops it cuts ran 64 to 340.
const APP_PACE_BURST: i64 = 60; // mechanism: the measured p99.9 above, so a normal item never waits
/// The seconds between an item's App reads past the burst: 60 a minute, above the p99.9 of 53.
const APP_PACE_S: i64 = 1; // mechanism: with APP_PACE_BURST, the sustained pace is one read a second

/// GCRA over the app-pace file's `ITEM NEXT-SLOT` lines at epoch T: the seconds ITEM's read waits and the file to
/// keep, ITEM's slot moved on and every slot already past dropped, so the file holds only items still in debt.
fn pace_slot(text: &str, item: &str, t: i64) -> (i64, String) {
    let mut kept = String::new();
    let mut prev = t;
    for l in text.lines() {
        let mut w = l.split_whitespace();
        let (Some(k), Some(slot)) = (w.next(), w.next().and_then(crate::count)) else {
            continue;
        };
        if k == item {
            prev = prev.max(slot);
        } else if slot > t {
            kept.push_str(&format!("{k} {slot}\n"));
        }
    }
    let next = prev + APP_PACE_S;
    kept.push_str(&format!("{item} {next}\n"));
    ((next - t - APP_PACE_BURST * APP_PACE_S).max(0), kept)
}

/// The seconds a wait on CI sleeps before its next read, WAITED seconds in: one a minute at first, then a fifth of
/// the time waited, at most five minutes. A finish is seen at most a fifth of the wait late, and an hour's wait
/// costs 20 reads, not 60: the 40 PRs whose checks stayed pending longest drew 4630 App reads on 2026-12-31 at the
/// old fixed minute (ar-13106). gh-run-wait and agent-land's check watch read on it.
pub(crate) fn poll_gap(waited: u64) -> u64 {
    (waited / POLL_GROWTH).clamp(POLL_FIRST_S, POLL_MAX_S)
}
const POLL_FIRST_S: u64 = 60; // mechanism: a CI run takes minutes, and every read costs a call
const POLL_GROWTH: u64 = 5; // mechanism: the gap is a fifth of the wait, so a finish is seen at most 20% late
const POLL_MAX_S: u64 = 300; // limit(fact): a finish is seen within five minutes of it, however long the wait

/// A run's output: each stream held, or None for one that went straight to this process's own.
struct Ran {
    rc: i32,
    out: Option<Vec<u8>>,
    err: Option<Vec<u8>>,
}

impl Ran {
    fn err(&self) -> &[u8] {
        self.err.as_deref().unwrap_or(&[])
    }
}

fn emit_out(b: &[u8]) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(b);
    let _ = o.flush();
}

fn emit_err(b: &[u8]) {
    let _ = std::io::stderr().lock().write_all(b);
}

/// One gh call's state: what bash kept in globals.
struct Gh {
    k: Knobs,
    args: Vec<String>,
    stdout_tty: bool,
    real: String,
    calls_dir: PathBuf,
    /// The nearest GH_RESERVE_CALLERS ancestor that let the read through, for the log.
    reserve_by: String,
    /// The secondary pause, doubled each time.
    rpause: i64,
    rate_s: i64,
    rate_why: String,
    /// The App's spent budget or back-off for this owner and bucket: its end and, for a back-off, its pause.
    spent_reset: Option<i64>,
    spent_pause: Option<String>,
    /// A `run view --log`'s private gh cache.
    lcache: Option<PathBuf>,
    bucket: String,
    tok: String,
}

impl Gh {
    /// The real gh with these arguments, marked as one this wrapper started (GH_WRAPPED, so a gh it
    /// starts again is not counted twice).
    fn real_cmd(&self, tok: &str, args: &[&str]) -> Command {
        let mut c = Command::new(&self.real);
        c.args(args)
            .env("GH_WRAPPED", "1")
            .env("GH_REAL", &self.real);
        if !tok.is_empty() {
            c.env("GH_TOKEN", tok);
        }
        if let Some(l) = &self.lcache {
            c.env("XDG_CACHE_HOME", l);
        }
        c
    }

    /// `timeout 5 <real> api rate_limit --jq <q>` on `tok` (gh's own when empty): its stdout, or
    /// None when it failed.
    fn probe(&self, tok: &str, q: &str) -> Option<String> {
        let mut c = Command::new("timeout");
        c.args(["5", &self.real, "api", "rate_limit", "--jq", q])
            .env("GH_WRAPPED", "1")
            .env("GH_REAL", &self.real)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if !tok.is_empty() {
            c.env("GH_TOKEN", tok);
        }
        let (rc, out) = fleet_base::code_and_out(&mut c);
        (rc == 0).then(|| out.trim_end_matches('\n').to_string())
    }

    /// The real gh once, on `tok` or on gh's own, each stream held when asked.
    fn exec_once(&self, tok: &str, cap_out: bool, cap_err: bool) -> Ran {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let mut c = self.real_cmd(tok, &args);
        c.stdin(Stdio::inherit());
        c.stdout(if cap_out {
            Stdio::piped()
        } else {
            Stdio::inherit()
        });
        c.stderr(if cap_err {
            Stdio::piped()
        } else {
            Stdio::inherit()
        });
        let ran = fleet_base::output(&mut c);
        if let Some(n) = fleet_base::signals::caught() {
            self.exit(128 + n);
        }
        match ran {
            Ok(o) => Ran {
                rc: crate::rc_of(o.status),
                out: cap_out.then_some(o.stdout),
                err: cap_err.then_some(o.stderr),
            },
            Err(e) => {
                let msg = format!("gh: {}: {e}\n", self.real);
                if !cap_err {
                    emit_err(msg.as_bytes());
                }
                Ran {
                    rc: 127,
                    out: cap_out.then(Vec::new),
                    err: cap_err.then(|| msg.into_bytes()),
                }
            }
        }
    }

    /// A GH_RESERVE_CALLERS program is above this gh; the nearest one's name is left in reserve_by.
    /// Reads /proc, or ps where there is none (macOS, where a script shows as its interpreter, so it waits).
    fn reserve_caller(&mut self) -> bool {
        let mut pid = std::os::unix::process::parent_id();
        let mut hops = 0;
        while pid > 1 && hops < MAX_HOPS {
            let name = prog_of(pid);
            if self.k.reserve_callers.split_whitespace().any(|w| w == name) {
                self.reserve_by = name;
                return true;
            }
            match parent_of(pid) {
                Some(p) => pid = p,
                None => return false,
            }
            hops += 1;
        }
        false
    }

    /// This call's row in the day's log; a failure to write it is dropped.
    fn log_call(&self, rc: i32) {
        let _ = self.try_log(rc);
    }

    fn try_log(&self, rc: i32) -> std::io::Result<()> {
        let dir = &self.calls_dir;
        let f = dir.join(format!("{}.tsv", fleet_base::clock::local_day(now())));
        if !f.is_file() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            sweep(dir);
        }
        let what: String = redact(&self.args)
            .chars()
            .map(|c| if c == '\t' || c == '\n' { ' ' } else { c }) // a tab in an argument would add a field to the row
            .take(160)
            .collect();
        let item = crate::env_set("AGENT_QUEUE_ITEM").unwrap_or_else(|| "-".into());
        let row = format!(
            "{}\t{}\t{rc}\t{}\t{item}\t{what}\t{}\n",
            now(),
            self.bucket,
            caller(),
            self.reserve_by
        );
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&f)?
            .write_all(row.as_bytes())
    }

    /// "<remaining> <reset epoch>" of the user's core REST bucket, one reading shared by every
    /// process: a reading older than GH_BUDGET_STALE_S is renewed by whoever gets the lock first
    /// (rate_limit costs nothing), the rest use the old one. A failed renewal stores "- -" so a dead
    /// network is retried once per stale window, not once per call.
    fn budget_left(&self) -> (String, String) {
        let f = self.calls_dir.join("budget");
        let read = || {
            let t = std::fs::read_to_string(&f).ok()?;
            let w: Vec<String> = t.split_whitespace().map(String::from).collect();
            Some((
                crate::nth(&w, 0).to_string(),
                crate::nth(&w, 1).to_string(),
                crate::nth(&w, 2).parse::<i64>().unwrap_or(0),
            ))
        };
        let (mut rem, mut reset, at) = read().unwrap_or(("-".into(), "-".into(), 0));
        let t = now();
        if t - at >= self.k.budget_stale_s {
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.calls_dir);
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .mode(0o600)
                .open(self.calls_dir.join("budget.lock"));
            // held until the renewal is written: whoever else is stale meanwhile reads the old one
            let held = lock.ok().filter(|l| l.try_lock().is_ok());
            if held.is_some() {
                let line = self
                    .probe("", r#".resources.core | "\(.remaining) \(.reset)""#)
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| "- -".into());
                let _ = write_private(&f, &format!("{line} {t}\n"));
            }
            if let Some((r, s, _)) = read() {
                (rem, reset) = (r, s);
            }
        }
        (rem, reset)
    }

    /// This read must wait (and stderr says why): the shared budget is under the reserve with its reset
    /// still ahead, no human is at a terminal (stdin and stdout; a dashboard in a pane reads gh through a
    /// pipe, so it waits), and no program above it is in GH_RESERVE_CALLERS. The process walk runs only
    /// under the reserve.
    fn defer_read(&mut self) -> bool {
        if !is_read(&self.args) || self.args.iter().any(|a| a == "rate_limit") {
            return false; // rate_limit: the free probe that shows the reset
        }
        if crate::nth(&self.args, 0) == "search" {
            return false; // spends the search and GraphQL buckets, never the core one this guards
        }
        if std::io::stdin().is_terminal() && self.stdout_tty {
            return false; // the human never waits, so never pays for the reading either
        }
        let (rem, reset) = self.budget_left();
        let (Some(rem), Some(reset)) = (crate::count(&rem), crate::count(&reset)) else {
            return false;
        };
        // GH_BUDGET_RESERVE (lib/gh-budget.sh, its one home, shared with fleet-assess): calls left
        // under which a read waits for the reset; the env wins, for a test. A value that is not a
        // number defers nothing, and says why on stderr.
        let reserve = crate::env_set("GH_BUDGET_RESERVE")
            .unwrap_or_else(agent_core::shlib::gh_budget_reserve);
        let Some(reserve) = crate::count(&reserve) else {
            eprintln!("gh: GH_BUDGET_RESERVE is not a whole number; no read waits for the reset");
            return false;
        };
        if rem >= reserve || reset <= now() || self.reserve_caller() {
            return false;
        }
        eprintln!(
            "gh: {rem} REST calls left, under the {reserve} kept for gates and merges; {} waits for the reset at {}",
            caller(),
            fleet_base::clock::local_clock(reset)
        );
        true
    }

    /// A read that can be buffered and run again. A terminal's stdout keeps gh's own colors and pager;
    /// a --watch, --web or --log is a long, interactive or streamed call; a download writes files a
    /// second run would trip on.
    fn retryable(&self) -> bool {
        (self.k.retry_tries > 1 || self.k.rate_tries > 1)
            && !self.stdout_tty
            && is_read(&self.args)
            && crate::nth(&self.args, 1) != "download"
            && !self.args.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "--watch" | "--web" | "-w" | "--log" | "--log-failed"
                )
            })
    }

    /// How long the user's read that failed with rate-limit error `err` waits before its next run
    /// (rate_s), or false with the reason in rate_why. A REST error names no bucket, so it waits for
    /// the earliest reset of one the free rate_limit probe reads at 0; if that was another bucket, the
    /// next run fails again and waits for the next one. A human at a terminal (stdin; stdout is never
    /// one here) never waits, as in defer_read: a `gh ... | jq` shows the limit.
    fn rate_wait(&mut self, err: &[u8]) -> bool {
        if std::io::stdin().is_terminal() {
            self.rate_why = "a human at a terminal does not wait".into();
            return false;
        }
        if !has(PRIMARY_ERR, err) {
            self.rate_s = self.rpause;
            self.rpause = (self.rpause * 2).min(self.k.rate_wait_cap_s);
            return true;
        }
        let keep = self.reserve_by.clone();
        let reserve = self.reserve_caller();
        self.reserve_by = keep; // the log column names who spent the reserve, not who waited
        if !reserve {
            self.rate_why =
                "its budget is spent, and only GH_RESERVE_CALLERS wait for the reset".into();
            return false;
        }
        // GraphQL counts points, so a costly query is refused with a few left: its own bucket's reset, then.
        let q = if contains(err, "GraphQL:") {
            ".resources.graphql.reset // 0"
        } else {
            "[.resources[] | select(.remaining == 0) | .reset] | min // 0"
        };
        let Some(reset) = self.probe("", q).as_deref().and_then(crate::count) else {
            self.rate_why = "its budget is spent and rate_limit gave no reset to wait for".into();
            return false;
        };
        let t = now();
        // A reset already past: the bucket refilled between the failure and the probe, so the next run goes now.
        if reset <= t {
            self.rate_s = 0;
            return true;
        }
        if reset - t > self.k.rate_wait_cap_s {
            self.rate_why = format!(
                "its budget is spent until {}, past the {}s GH_RATE_WAIT_CAP_S",
                fleet_base::clock::local_clock(reset),
                self.k.rate_wait_cap_s
            );
            return false;
        }
        self.rate_s = reset - t + below(self.k.rate_jitter_s);
        true
    }

    /// exec_once, and for a retryable read, again after a 5xx, a network error (ar-8614) or an
    /// unparseable reply (ar-4283: an annotations read answered "unexpected end of JSON input"), or
    /// after a rate limit's wait (rate_wait). The failed run's output is dropped, so a caller sees one
    /// answer, never a failure body followed by the retry's. Each stream goes where `cap_out` and
    /// `cap_err` say: held in the answer, or out to this process's own.
    fn exec_retry(&mut self, tok: &str, cap_out: bool, cap_err: bool) -> Ran {
        if !self.retryable() {
            return self.exec_once(tok, cap_out, cap_err);
        }
        let (mut n, mut rn, mut wait) = (1, 1, self.k.retry_base_s);
        let mut why = String::new();
        self.rpause = self.k.rate_pause_s;
        let mut r;
        loop {
            r = self.exec_once(tok, true, true);
            if r.rc == 0 {
                break;
            }
            if has(&self.k.rate_err, r.err()) {
                if !tok.is_empty() {
                    break; // the App's own budget: app_overflow decides at once who may rerun it
                }
                if rn >= self.k.rate_tries {
                    why = format!("still rate limited after {rn} runs");
                    break;
                }
                if !self.rate_wait(&r.err.clone().unwrap_or_default()) {
                    why = format!("rate limited, not waited: {}", self.rate_why);
                    break;
                }
                pause(self.rate_s);
                rn += 1;
                continue;
            }
            if n >= self.k.retry_tries || !has(&self.k.retry_err, r.err()) {
                break;
            }
            pause(wait);
            wait = (wait * 2).min(self.k.retry_cap_s);
            n += 1;
        }
        settle(r, &why, n, self.k.rate_tries, cap_out, cap_err)
    }

    fn spent_file(&self, okey: &str, bkt: &str) -> PathBuf {
        self.calls_dir.join(format!("app-spent-{okey}-{bkt}"))
    }

    /// The App is not to be tried on that bucket for the owner yet: the file holds "<reset>" of a
    /// spent budget, or "<until> <pause>" of a back-off (left in spent_reset and spent_pause).
    fn app_spent(&mut self, okey: &str, bkt: &str) -> bool {
        let t = std::fs::read_to_string(self.spent_file(okey, bkt)).unwrap_or_default();
        let mut w = t.lines().next().unwrap_or("").split_whitespace();
        let (reset, p) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
        match crate::count(reset) {
            Some(r) if r > now() => {
                self.spent_reset = Some(r);
                self.spent_pause = (!p.is_empty()).then(|| p.to_string());
                true
            }
            _ => false,
        }
    }

    /// After a rate-limit refusal, writes app-spent-<owner key>-<bucket>, so no read tries the App on
    /// that bucket again before it. A spent budget holds until the reset the free rate_limit probe reads
    /// on the App's token. A refusal that gives no reset (a secondary limit leaves budget, so it is not
    /// probed; a probe that failed or reads calls left) backs off GH_RATE_PAUSE_S, twice the last pause
    /// when the App has answered no read since (app_answered), up to GH_RATE_WAIT_CAP_S. A back-off
    /// still ahead is the one a read refused at the same time wrote: kept, so a burst doubles once.
    fn mark_app_refused(&mut self, okey: &str, bkt: &str, tok: &str, err: &[u8]) {
        let f = self.spent_file(okey, bkt);
        let mut reset = None;
        if has(PRIMARY_ERR, err) {
            let line = self
                .probe(
                    tok,
                    &format!(r#".resources.{bkt} | "\(.remaining) \(.reset)""#),
                )
                .unwrap_or_default();
            let mut w = line.split_whitespace();
            if w.next() == Some("0") {
                reset = w.next().and_then(crate::count);
            }
        }
        let mut pause = None;
        let reset = match reset {
            Some(r) => r,
            None => {
                if self.app_spent(okey, bkt) {
                    return;
                }
                let t = std::fs::read_to_string(&f).unwrap_or_default();
                let old = t
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .and_then(crate::count);
                let p = old
                    .map(|p| p * 2)
                    .unwrap_or(self.k.rate_pause_s)
                    .min(self.k.rate_wait_cap_s);
                pause = Some(p);
                now() + p
            }
        };
        self.spent_reset = Some(reset);
        self.spent_pause = pause.map(|p| p.to_string());
        let line = match pause {
            Some(p) => format!("{reset} {p}\n"),
            None => format!("{reset}\n"),
        };
        if std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.calls_dir)
            .is_ok()
        {
            let _ = write_private(&f, &line);
        }
    }

    /// The App answered a read, so a back-off that has passed is over and the next one starts at
    /// GH_RATE_PAUSE_S. One still ahead stays: this read left before it was written.
    fn app_answered(&mut self, okey: &str, bkt: &str) {
        let f = self.spent_file(okey, bkt);
        if f.exists() && !self.app_spent(okey, bkt) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// Paces one queue item's App reads, in every process it runs, to APP_PACE_BURST at once and one per
    /// APP_PACE_S after (GCRA: GH_CALLS_DIR/app-pace holds each item's next free slot, under its flock). A read past
    /// the burst sleeps until its slot, so a loop an agent wrote slows down instead of spending the installation's
    /// secondary limit for every caller: ucp-5068 read 1300 job logs in 5 minutes and hc-2350 2870 job lists in 14
    /// (2026-12-30, 31, ar-13106). The human at a terminal and a read with no item are not paced.
    fn pace_app(&self) {
        let item = fleet_base::var("AGENT_QUEUE_ITEM");
        if item.is_empty() || item.contains(char::is_whitespace) || std::io::stdin().is_terminal() {
            return;
        }
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.calls_dir);
        let f = self.calls_dir.join("app-pace");
        let Ok(lock) = agent_core::files::flock(&self.calls_dir.join("app-pace.lock")) else {
            return;
        };
        let t = now();
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let (wait, kept) = pace_slot(&text, &item, t);
        let _ = write_private(&f, &kept);
        drop(lock);
        if wait > 0 {
            eprintln!("gh: {item} reads the App faster than {APP_PACE_BURST} at once and one per {APP_PACE_S}s after; this read waits {wait}s");
            pause(wait);
        }
    }

    /// For a caller that set GH_APP_WAIT_UNTIL (epoch seconds, one deadline for all its reads), sleeps
    /// until the App's back-off ends or its spent budget resets (then 1 to GH_RATE_JITTER_S + 1
    /// seconds more) and starts this read over, on the App; returns when there is no such deadline or
    /// that time is past it. A batch job that reads for minutes loses its whole result to one exit 75
    /// (ar-11280: day-log's nightly).
    fn app_wait(&self) {
        let until = fleet_base::var("GH_APP_WAIT_UNTIL");
        let Some(until) = crate::count(&until).filter(|_| until.len() <= 12) else {
            return;
        };
        let Some(reset) = self.spent_reset.filter(|r| *r <= until) else {
            return;
        };
        let Ok(me) = fleet_base::checkout::own_exe() else {
            return;
        };
        let mut left = (reset - now()).max(0);
        if self.spent_pause.is_none() {
            left += 1 + below(self.k.rate_jitter_s);
        }
        remove(&self.lcache);
        if left > 0 {
            pause(left);
        }
        // The caller's own env, XDG_CACHE_HOME included: gh-app keeps its tokens there.
        let e = Command::new(me)
            .args(&self.args)
            .env_remove("GH_WRAPPED")
            .exec();
        eprintln!("gh: {e}");
        std::process::exit(126);
    }

    /// The App's budget refused this read. The human at a terminal (stdin and stdout, as in
    /// defer_read: a dashboard in a pane polls through a pipe) and a GH_RESERVE_CALLERS caller go on
    /// to the user's token (bucket user:app-denied); any other read exits 75 here, as defer_read's do,
    /// and says when the App's budget returns.
    fn app_overflow(&mut self, owner: &str) {
        if (std::io::stdin().is_terminal() && self.stdout_tty) || self.reserve_caller() {
            self.tok.clear();
            self.bucket = "user:app-denied".into();
            return;
        }
        self.app_wait();
        let when = match (&self.spent_pause, self.spent_reset) {
            (Some(_), Some(r)) => format!(
                "is rate limited, backing off until {}",
                fleet_base::clock::local_clock_s(r)
            ),
            (None, Some(r)) => format!("is spent until {}", fleet_base::clock::local_clock(r)),
            _ => "is rate limited".into(),
        };
        eprintln!(
            "gh: the GitHub App's budget for {owner} {when}; {} waits, since only GH_RESERVE_CALLERS and a terminal without a pipe use your token",
            caller()
        );
        self.bucket = "deferred:app".into();
        self.exit(75);
    }

    /// An App token for `owner` from gh-app: on exit 2 (no install) the call stays the user's.
    fn mint(&mut self, owner: &str) {
        let o = fleet_base::output(
            Command::new("gh-app")
                .args(["token", owner])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        match o {
            Ok(o) if o.status.success() => {
                self.tok = String::from_utf8_lossy(&o.stdout)
                    .trim_end_matches('\n')
                    .to_string();
                self.bucket = format!("app:{owner}");
            }
            Ok(o) if o.status.code() == Some(2) => {}
            _ => self.bucket = "user:app-error".into(),
        }
    }

    fn exit(&self, rc: i32) -> ! {
        self.log_call(rc);
        remove(&self.lcache);
        std::process::exit(rc)
    }
}

/// A retried run's result as the caller asked for it: each stream held or passed on, with one notice on stderr
/// when it still failed. Said only then: a notice on a recovered read would break `gh api ... 2>&1 | jq`.
fn settle(mut r: Ran, why: &str, n: i64, rate_tries: i64, cap_out: bool, cap_err: bool) -> Ran {
    let mut err = r.err.take().unwrap_or_default();
    if !why.is_empty() {
        if rate_tries > 1 {
            err.extend_from_slice(format!("gh: a read {why}\n").as_bytes());
        }
    } else if n > 1 && r.rc != 0 {
        err.extend_from_slice(
            format!("gh: a read still failing after {n} runs (a 5xx, a network error or an unparseable reply)\n")
                .as_bytes(),
        );
    }
    let out = r.out.take().unwrap_or_default();
    Ran {
        rc: r.rc,
        out: if cap_out {
            Some(out)
        } else {
            emit_out(&out);
            None
        },
        err: if cap_err {
            Some(err)
        } else {
            emit_err(&err);
            None
        },
    }
}

/// Deletes day logs over 7 days old and app-spent files over a day old, as `find -mtime +N` does
/// (whole days, rounded down).
fn sweep(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let keep_days = if name.ends_with(".tsv") {
            7
        } else if name.starts_with("app-spent-") {
            1
        } else {
            continue;
        };
        let age = e
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| m.elapsed().ok())
            .map(|d| d.as_secs() / 86_400);
        if age.is_some_and(|d| d > keep_days) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A sandboxed HOME (a test's temp home) never reaches GitHub. A test that forgot to put its gh stub
/// first on PATH acts on the real repos with the real token otherwise: tests/playground-night.sh
/// started hd.yml and soak.yml on unity-core-playground main on 2026-11-12.
fn sandboxed(home: &str) -> bool {
    let acct = account_home();
    if acct.is_empty() || canon(if home.is_empty() { "/" } else { home }) == canon(&acct) {
        return false;
    }
    let shown = if home.is_empty() { "unset" } else { home };
    eprintln!("gh: HOME is {shown}, not {acct}: a sandboxed caller never reaches GitHub");
    true
}

/// The real gh: GH_REAL, refused when it is this wrapper, else the first gh on PATH that is not a copy of it.
fn real_gh(me: &Me) -> Option<String> {
    if let Some(r) = crate::env_set("GH_REAL") {
        me.refuse(&r);
        return Some(r);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|d| d.join("gh"))
        .find(|p| p.is_file() && agent_core::paths::executable(p) && !me.copy(p));
    if found.is_none() {
        let shown = me
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        eprintln!("gh: no gh on PATH besides this wrapper ({shown})");
    }
    found.map(|p| p.to_string_lossy().into_owned())
}

/// gh's `main`: every argument is the real gh's.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // read before any capture of ours: a routed `gh api` writes to a pipe
    let stdout_tty = std::io::stdout().is_terminal();
    let me = Me::new();
    if crate::env_set("GH_WRAPPED").is_some() {
        // a gh that gh itself started: already counted
        let Some(real) = crate::env_set("GH_REAL") else {
            eprintln!("gh: GH_REAL: parameter null or not set");
            return 1;
        };
        me.refuse(&real);
        let e = Command::new(&real).args(&args).exec();
        eprintln!("gh: {real}: {e}");
        return 126;
    }
    let home = fleet_base::var("HOME");
    if sandboxed(&home) {
        return 3;
    }
    let Some(real) = real_gh(&me) else {
        return 127;
    };
    let calls_dir = crate::env_set("GH_CALLS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            crate::env_set("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{home}/.local/state")))
                .join("gh-calls")
        });
    let k = Knobs::from_env();
    let mut gh = Gh {
        rpause: k.rate_pause_s,
        k,
        args,
        stdout_tty,
        real,
        calls_dir,
        reserve_by: "-".into(),
        rate_s: 0,
        rate_why: String::new(),
        spent_reset: None,
        spent_pause: None,
        lcache: None,
        bucket: "user".into(),
        tok: String::new(),
    };
    run(&mut gh)
}

fn run(gh: &mut Gh) -> i32 {
    let (mut owner, mut okey, mut abkt) = (String::new(), String::new(), String::new());
    if crate::env_set("GH_TOKEN").is_some() || crate::env_set("GITHUB_TOKEN").is_some() {
        gh.bucket = "env".into();
    } else if let Some(o) = route_owner(&gh.args) {
        // GitHub logins ignore case: every spelling shares one app-spent file
        okey = o.to_lowercase();
        abkt = app_bucket(&gh.args).into();
        owner = o;
        if gh.app_spent(&okey, &abkt) {
            gh.app_overflow(&owner);
        } else {
            gh.mint(&owner);
        }
    }
    if gh.tok.is_empty() && gh.bucket != "env" && gh.defer_read() {
        gh.bucket = "user:deferred".into();
        gh.exit(75);
    }
    // A run log read gets a gh cache of its own, removed at exit (ar-3133, ar-3387). `gh run view --log`
    // and `--log-failed` cache the whole run's log zip under XDG_CACHE_HOME/gh, write it non-atomically
    // and trust any entry that exists, so one interrupted write failed that run for every later reader
    // ("zip: not a valid zip file"). fleet-bench's hold read, hub-core's job log and ci-failures each
    // keep their own copy of what they read, so gh's copy was never reused.
    if crate::nth(&gh.args, 0) == "run"
        && crate::nth(&gh.args, 1) == "view"
        && gh.args.iter().any(|a| a == "--log" || a == "--log-failed")
    {
        gh.lcache = agent_core::files::private_temp_dir("gh-cache").ok();
        // A caller's timeout signals the whole group: the real gh dies, and exec_once exits through
        // Gh::exit, which removes the cache. Default handling would end this process first and leave
        // a whole run's log zip in tmpfs, which nothing sweeps.
        use fleet_base::signals::{catch, SIGHUP, SIGINT, SIGTERM};
        catch(&[SIGHUP, SIGINT, SIGTERM]);
    }
    let rc = if !gh.tok.is_empty() {
        via_app(gh, &owner, &okey, abkt)
    } else {
        gh.exec_retry("", false, false).rc
    };
    gh.exit(rc)
}

/// The call on the App token, falling back to the user when GitHub refuses it.
fn via_app(gh: &mut Gh, owner: &str, okey: &str, mut abkt: String) -> i32 {
    // A refused App token (uninstalled, revoked, a missing permission) must not fail the read: rerun
    // it on the user. Its own budget spent is app_overflow's to decide, checked first, as GitHub
    // sends that as a 403 too. stderr is held so only the answer that counts shows, and so is the
    // stdout of `gh api`, which prints the refusal's JSON body there; a routed `gh api` read
    // therefore arrives whole once gh exits, never streamed. Other commands print errors on stderr
    // only, so their stdout streams, except a retryable read, which exec_retry buffers.
    let tok = gh.tok.clone();
    gh.pace_app();
    let r = gh.exec_retry(&tok, crate::nth(&gh.args, 0) == "api", true);
    if r.rc != 0 && has(&gh.k.rate_err, r.err()) {
        if contains(r.err(), "GraphQL:") {
            abkt = "graphql".into();
        }
        gh.mark_app_refused(okey, &abkt, &tok, r.err());
        gh.app_overflow(owner);
        gh.exec_retry("", false, false).rc
    } else if r.rc != 0 && has(DENIED_ERR, r.err()) {
        gh.bucket = "user:app-denied".into();
        gh.exec_retry("", false, false).rc
    } else {
        if r.rc == 0 {
            gh.app_answered(okey, &abkt);
        }
        if let Some(o) = &r.out {
            emit_out(o);
        }
        emit_err(r.err());
        r.rc
    }
}

/// The App bucket a routed read spends: pr and issue reads go through GraphQL.
fn app_bucket(args: &[String]) -> &'static str {
    match (crate::nth(args, 0), crate::nth(args, 1)) {
        ("pr", "list" | "view" | "checks") | ("issue", "list" | "view") => "graphql",
        _ => "core",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_items_app_reads_go_at_once_up_to_the_burst_then_one_per_pace_and_other_items_keep_their_own_slot(
    ) {
        let (mut text, t) = (String::new(), 1000);
        for n in 1..=APP_PACE_BURST {
            let (wait, kept) = pace_slot(&text, "ucp-5068", t);
            assert_eq!(wait, 0, "read {n} of the burst");
            text = kept;
        }
        let (wait, kept) = pace_slot(&text, "ucp-5068", t);
        assert_eq!(wait, APP_PACE_S);
        // Another item in the same second reads at once, and the first keeps its debt.
        let (wait, kept) = pace_slot(&kept, "ar-1", t);
        assert_eq!(wait, 0);
        assert_eq!(
            kept,
            format!(
                "ucp-5068 {}\nar-1 {}\n",
                t + APP_PACE_BURST + APP_PACE_S,
                t + APP_PACE_S
            )
        );
        // Once its slots are past, an item's line is dropped and its next read starts a fresh burst.
        let later = t + APP_PACE_BURST + 10;
        let (wait, kept) = pace_slot(&kept, "hc-2350", later);
        assert_eq!(
            (wait, kept),
            (0, format!("hc-2350 {}\n", later + APP_PACE_S))
        );
        // A line that is no `ITEM SLOT` pair is dropped, never a panic.
        assert_eq!(pace_slot("junk\nx y\n", "a", 5), (0, "a 6\n".into()));
    }

    #[test]
    fn a_ci_wait_reads_each_minute_at_first_then_a_fifth_of_the_wait_in_at_most_five_minutes() {
        assert_eq!(poll_gap(0), 60);
        assert_eq!(poll_gap(299), 60);
        assert_eq!(poll_gap(600), 120);
        assert_eq!(poll_gap(1500), 300);
        assert_eq!(poll_gap(6 * 3600), 300);
    }

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn redact_blanks_values() {
        assert_eq!(redact(&v("secret set X --body y")), "secret set");
        assert_eq!(
            redact(&v("pr edit 5 --body x -fa=b --header=h -H y")),
            "pr edit 5 --body _ -f_ --header=_ -H _"
        );
    }

    #[test]
    fn reads() {
        assert!(is_read(&v("api repos/a/b/pulls")));
        assert!(!is_read(&v("api repos/a/b/pulls -X POST")));
        assert!(!is_read(&v("api graphql")));
        assert!(is_read(&v("api repos/a/b --method=get")));
        assert!(!is_read(&v("pr merge 5")));
    }

    #[test]
    fn size_mismatch_reads_no_bytes() {
        let d = std::env::temp_dir().join(format!("gh-wrap-same-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (me, short, twin) = (d.join("me"), d.join("short"), d.join("twin"));
        std::fs::write(&me, b"wrapper-bytes").unwrap();
        std::fs::write(&short, b"gh").unwrap();
        std::fs::write(&twin, b"wrapper-bytes").unwrap();
        let w = Me {
            path: Some(me),
            bytes: std::cell::OnceCell::new(),
        };
        assert!(!w.same_bytes(&short));
        assert!(w.bytes.get().is_none(), "a size mismatch read this binary");
        assert!(w.same_bytes(&twin));
        assert!(w.bytes.get().is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn owners() {
        assert_eq!(owner_of("acme/x").as_deref(), Some("acme"));
        assert_eq!(
            owner_of("https://github.com/acme/x").as_deref(),
            Some("acme")
        );
        assert_eq!(owner_of("host/acme/x"), None);
        assert_eq!(
            route_owner(&v("run view 5 -R acme/x")).as_deref(),
            Some("acme")
        );
        assert_eq!(route_owner(&v("pr view 5 -R acme/x")), None);
        assert_eq!(
            route_owner(&v("api repos/acme/x/runs")).as_deref(),
            Some("acme")
        );
        assert_eq!(route_owner(&v("api repos/acme/x/runs -f a=b")), None);
        assert_eq!(
            route_owner(&v("pr checks https://github.com/acme/x/pull/5")).as_deref(),
            Some("acme")
        );
    }
}
