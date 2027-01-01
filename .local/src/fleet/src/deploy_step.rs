//! `agentctl-deploy-step <item slug>`: run one After deploy: or after-merge command step agent-land filed as a job
//! item, with no Claude session. Under an agentctl start the slug is the start's argument ([`proof::start_args`]).
//!
//! Two task shapes, both run on the tools host (its lease holder: rbw, the cluster login and the checkouts are
//! there, ar-7584) in the repo's checkout (project-map.json):
//! - After deploy: the line "<owner/repo>#<N> (merge <sha>) left this step for once its change is live: <step>"
//!   (agent-land deploy_steps). The step runs once the checkout holds the merge, pulled when it does not:
//!   dotfiles-autopull --now for the two stowed repos, where the checkout moving is the deploy, again while a cut
//!   build holds the checkout behind its upstream ([`AUTOPULL`], ar-12450); a fast-forward to its upstream for any
//!   other (ar-10657). A step that needs a service's rollout too waits on it in its own
//!   command, or fails into a session.
//! - after-merge: the line "<owner/repo>#<N> (merge <sha>) changed ... leaves this step for every merge that
//!   changes <paths>: <step>" (agent-land after_merge_add). The checkout is fast-forwarded to its upstream, the
//!   base's tip, so the run carries every merge since. With a "Command: <command>" line (ar-10524),
//!   "<command> --check --diff" runs, and only when it exits 0 the command itself; when it exits 2 or 4 (a host
//!   failed or was unreachable) the command runs with --limit naming the hosts its PLAY RECAP shows failed=0
//!   unreachable=0, then FAILED naming the rest as the --limit list a session applies with (ar-12110). With none,
//!   the step itself runs once. A "Roles: all" item runs only "<command> --check --diff" and applies nothing
//!   (ar-10930): WORKED when every host of its PLAY RECAP is clean, else FAILED naming those hosts.
//!
//! Its output goes to stdout, which the agentctl run ledger keeps, and to `$INBOX/<slug>.log`, each run's less its
//! diff lines ([`DropDiff`]): a --check --diff prints a templated secret (ar-12082). WORKED when the step exits 0;
//! FAILED when a run exits non-zero, the checkout lacks the merge or does not fast-forward, or the item, its step or
//! the tools host cannot be read. reap_jobs closes the item on that word (QUEUE.md "Job items").

use crate::host_ssh;
use crate::hosts;
use crate::proof::{self, Env};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

const NAME: &str = "deploy-step";
const USAGE: &str =
    "usage: agentctl-deploy-step <item slug> (agentctl start deploy-step -- <slug>)";
/// The line that stands for each run of dropped diff lines.
const DROPPED: &str =
    "diff lines dropped: a --diff can print a templated secret; re-run the check where it runs to read them";

/// A fetch, then a fast-forward to the checkout's upstream; a checkout off its base or diverged fails it, which is
/// a session's. Never `git pull`: it merges what FETCH_HEAD lists, and a second fetch in the checkout meanwhile
/// (release-state's) adds its own line, so pull read two heads and refused (ar-10942).
const FF: &str = r#"{ { GIT_TERMINAL_PROMPT=0 git fetch -q && git merge -q --ff-only "@{u}"; } 2>&1 || { echo "$1 does not fast-forward to its upstream"; exit 1; }; }"#; // mechanism: the host's shell script
/// The stowed checkouts' own pull, which is their deploy: a foreground pass, run again while the checkout lacks the
/// merge its fetched upstream holds, up to the passes autopull says a merge waits on (--passes). A pass
/// whose pre-merge build its budget cut holds the checkout and files a backstop pass (hold_checkout); the next
/// foreground pass waits on the pass lock behind it, then resumes the build, so each round waits on a pass ending,
/// never on a timer. An upstream without the merge gives a pass nothing to move, so it stops there.
/// One pass ran and failed the live check on #7619's step while a cut build held the checkout (ar-12450).
const AUTOPULL: &str = r#"i=0 n=''
until git merge-base --is-ancestor "$2" HEAD 2>/dev/null; do
  [ -n "$n" ] || n=$(dotfiles-autopull --passes 2>/dev/null)
  [[ "$n" =~ ^[0-9]+$ ]] || { echo "dotfiles-autopull --passes printed no count: '$n'"; exit 1; }
  [ "$i" -lt "$n" ] || break
  if [ "$i" -gt 0 ]; then
    git merge-base --is-ancestor "$2" '@{u}' 2>/dev/null || break
    echo "$1 is at $(git rev-parse --short HEAD), short of merge $2 its upstream holds, after pass $i of $n: running the next" >&2
  fi
  i=$((i + 1))
  dotfiles-autopull --now "$1" >/dev/null
done"#; // mechanism: the host's shell script
/// A repo that is not stowed: a merge its upstream holds is fast-forwarded to ([`FF`]); one only a fetched remote
/// branch other than the upstream holds merged into a base this checkout does not follow, so it is live there and
/// the step runs in the checkout as it is, with BASE naming that branch. Why: platform's checkout follows develop, and
/// #2037's step, merged into main (the branch prod Flux reconciles), could never be live by HEAD (2026-12-31).
/// A checkout with no upstream (a detached HEAD) never reads another branch as the base; it fails in [`FF`].
const OTHER_BASE: &str = r#"git merge-base --is-ancestor "$2" HEAD 2>/dev/null || {
  GIT_TERMINAL_PROMPT=0 git fetch -q 2>&1
  up=$(git rev-parse -q --verify --symbolic-full-name '@{u}' 2>/dev/null)
  if [ -n "$up" ] && ! git merge-base --is-ancestor "$2" "$up" 2>/dev/null; then
    BASE=$(git for-each-ref --contains "$2" --format='%(refname)' refs/remotes | grep -v '/HEAD$' | head -n 1)
  fi
  [ -n "$BASE" ] || FF_CMD
}"#; // mechanism: the host's shell script
/// Live first: the checkout holds the merge after its shape's pull, or the pull named the BASE branch that holds it
/// ([`OTHER_BASE`]). Its own call, so the step's exit code is never mistaken for this check's. $1 the checkout,
/// $2 the merge, $3 the pull.
const LIVE: &str = r#"cd "$1" || { echo "no checkout at $1"; exit 1; }
BASE=''
eval "$3"
if [ -n "$BASE" ]; then echo "merge $2 is on ${BASE#refs/remotes/}, a base $1 does not follow; the step runs in the checkout at $(git rev-parse --short HEAD)"; exit 0; fi
git merge-base --is-ancestor "$2" HEAD 2>/dev/null || { echo "$1 is at $(git rev-parse --short HEAD 2>/dev/null), not at or past merge $2"; exit 1; }"#; // mechanism: the host's shell script
/// Live first for a PR into a base the checkout does not track (a platform infra PR into main, whose checkout
/// tracks develop: #2033's step failed `not at or past merge`, since develop never holds it): the fetched
/// `origin/<base>` holds the merge, and the step runs in a detached worktree of it, so a step that runs a repo file
/// reads the merged tree, never the checkout's. A checkout that tracks the base takes [`LIVE`]. $1 the checkout, $2
/// the merge, $3 the pull, $4 the base, $5 the worktree's name under ~/.worktrees; the last line, `run in: <dir>`,
/// names the worktree ([`RUN_IN`]).
const LIVE_BASE: &str = r#"cd "$1" || { echo "no checkout at $1"; exit 1; }
u=$(git rev-parse --abbrev-ref '@{u}' 2>/dev/null)
if [ "${u#*/}" = "$4" ]; then
  eval "$3"
  git merge-base --is-ancestor "$2" HEAD 2>/dev/null || { echo "$1 is at $(git rev-parse --short HEAD 2>/dev/null), not at or past merge $2"; exit 1; }
  exit 0
fi
GIT_TERMINAL_PROMPT=0 git fetch -q origin "$4" 2>&1 || { echo "$1 does not fetch origin $4"; exit 1; }
git merge-base --is-ancestor "$2" "origin/$4" 2>/dev/null || { echo "origin/$4 in $1 is at $(git rev-parse --short "origin/$4" 2>/dev/null), not at or past merge $2"; exit 1; }
w="$HOME/.worktrees/$5"
git worktree remove --force "$w" 2>/dev/null
git worktree add -q --detach "$w" "origin/$4" 2>&1 || { echo "no worktree of origin/$4 at $w"; exit 1; }
echo "$1 tracks ${u:-no upstream}, not $4, so the step runs in a worktree at origin/$4 ($(git rev-parse --short "origin/$4"))"
echo "run in: $w""#; // mechanism: the host's shell script
/// The last line of [`LIVE_BASE`] that names the worktree the step runs in.
const RUN_IN: &str = "run in: ";
/// The worktree [`LIVE_BASE`] made, removed once the step ran, whatever its exit. $1 the checkout, $2 the worktree.
const DROP_WT: &str = r#"cd "$1" && git worktree remove --force "$2""#; // mechanism: the host's shell script
/// One step line in the checkout: $1 the checkout, $2 the command line, $3 the epoch its GitHub reads wait out a
/// rate limit to (`GH_APP_WAIT_UNTIL`, .local/bin/gh). A step runs with no session, so a back-off waits rather than
/// failing it into one: an App back-off of minutes failed #7754's `watch-companion-loop resolve` (2026-12-30).
/// The hour sits inside the runner's 4h RuntimeMaxSec (agentctl MAX_RUNTIME, unset in deploy-step.conf).
const IN_DIR: &str = r#"cd "$1" && export GH_APP_WAIT_UNTIL="$3" && eval "$2""#; // mechanism: the host's shell script

/// The After deploy: item's line naming its PR's base, written by agent-land (land/run/after.rs deploy_steps).
pub const BASE: &str = "Base: ";

/// What the item's task asks for.
#[derive(Debug, Default, PartialEq)]
pub struct Job {
    pub repo: String,
    pub sha: String,
    pub step: String,
    /// The shell line that brings the checkout to the merge.
    pub pull: String,
    /// A Command: item: its command runs with --check --diff first.
    pub check: bool,
    /// A "Roles: all" item: the check run alone, read by its PLAY RECAP.
    pub check_only: bool,
    /// An After deploy: item's "Base: <branch>" line, the branch its PR merged into ([`LIVE_BASE`]); empty on an
    /// item filed before agent-land wrote it, which the checkout's own upstream stands for.
    pub base: String,
}

/// `<repo>#<N> (merge <sha>) ` at the head of `line`: the repo, the sha and the rest.
fn head(line: &str) -> Option<(&str, &str, &str)> {
    let (tag, rest) = line.split_once(' ')?;
    let (repo, n) = tag.rsplit_once('#')?;
    if repo.is_empty() || !fleet_base::ere::digits(n) {
        return None;
    }
    let (sha, rest) = rest.strip_prefix("(merge ")?.split_once(") ")?;
    (!sha.is_empty()
        && sha
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some((repo, sha, rest))
}

/// The After deploy: line's repo, sha and step; the step is empty for a line with none.
fn after_deploy(line: &str) -> Option<(&str, &str, &str)> {
    let (repo, sha, rest) = head(line)?;
    let step = rest.strip_prefix("left this step for once its change is live: ")?;
    Some((repo, sha, step))
}

/// The after-merge line's repo, sha and step, the step after the last "leaves this step" phrase that reads as one.
fn after_merge(line: &str) -> Option<(&str, &str, &str)> {
    const MARK: &str = " leaves this step for every merge that changes ";
    let (repo, sha, rest) = head(line)?;
    let rest = rest.strip_prefix("changed ")?;
    let mut end = rest.len();
    while let Some(at) = rest[..end].rfind(MARK) {
        let after = &rest[at + MARK.len()..];
        if let Some((paths, step)) = after.split_once(' ') {
            if paths.len() > 1 && paths.ends_with(':') && !step.is_empty() {
                return Some((repo, sha, step));
            }
        }
        end = at + MARK.len() - 1;
    }
    None
}

/// The job `task` names, or the FAILED words when it names none.
pub fn job(slug: &str, task: &str) -> Result<Job, String> {
    let lines = || task.lines();
    let unreadable = |l: &str| format!("unreadable step line: {l}");
    if let Some((l, (repo, sha, step))) = lines().find_map(|l| after_deploy(l).map(|j| (l, j))) {
        if step.is_empty() {
            return Err(unreadable(l));
        }
        let pull = match agent_core::names::basename(repo) {
            ".dotfiles" | ".dotfiles-private" => AUTOPULL.to_string(),
            _ => OTHER_BASE.replace("FF_CMD", FF),
        };
        let base = lines().find_map(|l| l.strip_prefix(BASE)).unwrap_or("");
        return Ok(Job {
            repo: repo.into(),
            sha: sha.into(),
            step: step.into(),
            pull,
            base: base.trim().into(),
            ..Default::default()
        });
    }
    if let Some((repo, sha, step)) = lines().find_map(after_merge) {
        let cmd = lines().find_map(|l| l.strip_prefix("Command: "));
        return Ok(Job {
            repo: repo.into(),
            sha: sha.into(),
            step: cmd.unwrap_or(step).into(),
            pull: FF.into(),
            check: cmd.is_some(),
            check_only: cmd.is_some() && lines().any(|l| l == "Roles: all"),
            base: String::new(),
        });
    }
    Err(format!(
        "queue item {slug} names no After deploy: or after-merge step (no '<repo>#<N> (merge <sha>) left this step' or '... leaves this step for every merge' line)"
    ))
}

/// One host of a PLAY RECAP.
#[derive(Debug, Default, PartialEq)]
pub struct Recap {
    pub host: String,
    pub changed: u64,
    pub failed: u64,
    pub unreachable: u64,
}

impl Recap {
    fn line(&self) -> String {
        format!(
            "{} changed={} failed={} unreachable={}",
            self.host, self.changed, self.failed, self.unreachable
        )
    }
    /// A plain inventory name, the only kind put in the eval'd --limit.
    fn plain(&self) -> bool {
        let h = &self.host;
        !h.is_empty()
            && h.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    }
}

/// The hosts of `log`'s last PLAY RECAP, color codes cut; None when it holds no recap host line.
pub fn recap(log: &str) -> Option<Vec<Recap>> {
    let mut hosts = Vec::new();
    let mut inside = false;
    for raw in log.lines() {
        let l = strip_color(raw);
        if l.starts_with("PLAY RECAP") {
            inside = true;
            hosts.clear();
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        if !(inside && f.len() > 2 && f[1] == ":" && f[2].starts_with("ok=")) {
            continue;
        }
        let mut r = Recap {
            host: f[0].into(),
            ..Default::default()
        };
        for kv in &f[2..] {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            let v = v.parse().unwrap_or(0);
            match k {
                "changed" => r.changed = v,
                "failed" => r.failed = v,
                "unreachable" => r.unreachable = v,
                _ => {}
            }
        }
        hosts.push(r);
    }
    (!hosts.is_empty()).then_some(hosts)
}

/// `s` less its SGR color codes (`ESC [ <digits;> m`).
fn strip_color(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("\x1b[") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 2..];
        let n = tail
            .find(|c: char| !(c.is_ascii_digit() || c == ';'))
            .unwrap_or(tail.len());
        if tail[n..].starts_with('m') {
            rest = &tail[n + 1..];
        } else {
            out.push('\x1b');
            rest = &rest[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// `s` less the CSI sequences at its head (`ESC [`, parameter bytes, intermediate bytes, a final byte).
fn strip_lead_csi(mut s: &str) -> &str {
    loop {
        let Some(t) = s.strip_prefix("\x1b[") else {
            return s;
        };
        let b = t.as_bytes();
        let mut i = 0;
        while i < b.len() && (0x30..=0x3f).contains(&b[i]) {
            i += 1;
        }
        while i < b.len() && (0x20..=0x2f).contains(&b[i]) {
            i += 1;
        }
        if i < b.len() && (0x40..=0x7e).contains(&b[i]) {
            s = &t[i + 1..];
        } else {
            return s;
        }
    }
}

/// A run's output less every line that can quote a changed file, color codes cut first: inside a diff block (from
/// a `--- `/`+++ ` header pair or an `@@` hunk line to the first line that is not diff syntax) every body line,
/// context included; outside one every line starting + or -; and any line holding an escape that is not a leading
/// CSI. Headers and hunk lines stay, and one line in place of each dropped run says how many went. Line by line,
/// holding back only a `--- ` line until the next says whether it opens a header pair, so a step killed mid-run
/// leaves its output so far. The rule of the -fix task's drop_diff_lines (fleet dispatch startrows.rs, ar-10715);
/// a templated password has no shape a pattern scrub could match, so the whole line goes (ar-12082).
#[derive(Default)]
pub struct DropDiff {
    /// The held line: as printed, as read, and whether it holds no stray escape.
    held: Option<(String, String, bool)>,
    diff: bool,
    hdr: bool,
    n: usize,
}

impl DropDiff {
    /// Take one line; `out` gets each line that is decided and kept.
    pub fn line(&mut self, raw: &str, out: &mut impl FnMut(&str)) {
        let raw = strip_color(raw);
        let l = strip_lead_csi(&raw).to_string();
        let ok = !l.contains('\x1b');
        if self.held.is_some() {
            self.decide(&l, ok, out);
        }
        let open = ok && l.starts_with("--- ");
        self.held = Some((raw, l, ok));
        if !open {
            self.decide("", false, out);
        }
    }

    /// The end of the output: the held line decided, the last dropped run counted.
    pub fn finish(&mut self, out: &mut impl FnMut(&str)) {
        if self.held.is_some() {
            self.decide("", false, out);
        }
        self.flush(out);
    }

    fn flush(&mut self, out: &mut impl FnMut(&str)) {
        if self.n > 0 {
            out(&format!("[{} {DROPPED}]", self.n));
            self.n = 0;
        }
    }

    /// Decide the held line, with the line after it (none at the end).
    fn decide(&mut self, next: &str, next_ok: bool, out: &mut impl FnMut(&str)) {
        let Some((raw, l, ok)) = self.held.take() else {
            return;
        };
        let c = l.chars().next();
        let starts = ok && next_ok && l.starts_with("--- ") && next.starts_with("+++ ");
        let drop = if !ok {
            true
        } else if starts || (self.hdr && l.starts_with("+++ ")) || l.starts_with("@@") {
            self.diff = true;
            false
        } else if self.diff && c.is_none_or(|c| " +-\\".contains(c)) {
            true
        } else {
            self.diff = false;
            matches!(c, Some('+' | '-'))
        };
        self.hdr = starts;
        if drop {
            self.n += 1;
            return;
        }
        self.flush(out);
        out(&raw);
    }
}

/// One run of the tool: where it runs and where it writes.
struct Run {
    proof: Env,
    host: String,
    hosts: host_ssh::Env,
    log: std::path::PathBuf,
}

impl Run {
    /// `bash -c <script> deploy-step <args>` on the tools host, its stdout and stderr joined into one reader.
    fn start(
        &self,
        script: &str,
        args: &[&str],
    ) -> Result<(std::process::Child, std::io::PipeReader), i32> {
        let mut cmd = vec!["bash".to_string(), "-c".into(), script.into(), NAME.into()];
        cmd.extend(args.iter().map(|a| a.to_string()));
        let argv = host_ssh::argv(&self.host, cmd, &self.hosts)?;
        let joined = std::io::pipe().and_then(|(r, w)| Ok((r, w.try_clone()?, w)));
        let (r, w1, w2) = joined.map_err(|e| {
            eprintln!("agentctl-deploy-step: no pipe: {e}");
            1
        })?;
        let mut c = Command::new(&argv[0]);
        c.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(w1)
            .stderr(w2);
        let child = fleet_base::spawn(&mut c).map_err(|e| {
            eprintln!("agentctl-deploy-step: {}: {e}", argv[0]);
            127
        })?;
        drop(c);
        Ok((child, r))
    }

    /// Exit and joined output of `script` on the host, the output's trailing newlines cut.
    fn capture(&self, script: &str, args: &[&str]) -> (i32, String) {
        let (mut child, mut r) = match self.start(script, args) {
            Ok(x) => x,
            Err(rc) => return (rc, String::new()),
        };
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut r, &mut b);
        let rc = child.wait().map(crate::rc_of).unwrap_or(1);
        (
            rc,
            String::from_utf8_lossy(&b).trim_end_matches('\n').into(),
        )
    }

    /// One command line in the checkout on the host, its output less its diff lines to stdout and the log; its exit.
    fn stream(&self, dir: &str, line: &str) -> i32 {
        let wait = (fleet_base::clock::now() + crate::GH_WAIT_S).to_string();
        let (mut child, r) = match self.start(IN_DIR, &[dir, line, &wait]) {
            Ok(x) => x,
            Err(rc) => return rc,
        };
        let mut log = self.append();
        let mut out = |s: &str| tee(&mut log, s);
        let mut filter = DropDiff::default();
        let mut reader = BufReader::new(r);
        let mut buf = Vec::new();
        while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            let s = String::from_utf8_lossy(&buf);
            filter.line(s.strip_suffix('\n').unwrap_or(&s), &mut out);
            buf.clear();
        }
        filter.finish(&mut out);
        child.wait().map(crate::rc_of).unwrap_or(1)
    }

    fn append(&self) -> Option<File> {
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.log)
            .ok()
    }

    /// FAILED with its reason, said on stdout too so the ledger's output range carries it.
    fn fail(&self, words: &str) -> i32 {
        fail(&self.proof, words)
    }
}

/// `s` as one line on stdout and in the log.
fn tee(log: &mut Option<File>, s: &str) {
    let mut so = std::io::stdout().lock();
    let _ = writeln!(so, "{s}");
    let _ = so.flush();
    if let Some(f) = log {
        let _ = writeln!(f, "{s}");
    }
}

fn fail(env: &Env, words: &str) -> i32 {
    println!("deploy-step: FAILED: {words}");
    if env.name == NAME {
        proof::outcome(env, NAME, "FAILED", words, &[]);
    }
    1
}

fn slug_ok(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The item's task, empty when it cannot be read.
fn task_of(slug: &str) -> String {
    let (rc, out) = fleet_base::code_and_out(
        Command::new("agent-queue")
            .args(["show", slug, "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    fleet_base::json::parse(&out)
        .filter(|_| rc == 0)
        .map(|v| v.str_at("task").to_string())
        .unwrap_or_default()
}

/// The tools lease holder, this host when it holds the lease: the one host with rbw and the cluster login.
fn tools_host() -> Result<String, String> {
    match hosts::lease_holder("tools") {
        None => Err("no tools lease holder is known, so there is no host with rbw and the cluster login to run on".into()),
        Some(h) if h.is_empty() => Ok(hosts::this_host()),
        Some(h) => Ok(h),
    }
}

/// The repo's checkout from project-map.json.
fn checkout(repo: &str) -> Result<String, String> {
    let name = agent_core::names::basename(repo);
    crate::registry()
        .and_then(|r| r.repo_path(&r.canonical(name)).map(String::from))
        .filter(|d| !d.is_empty())
        .ok_or_else(|| format!("{name} has no checkout in project-map.json"))
}

pub fn main(args: &[String]) -> i32 {
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!("{USAGE}");
        return 0;
    }
    let env = Env::from_env();
    let mut args = args.to_vec();
    if args.is_empty() && env.name == NAME {
        let raw = proof::start_args(&env, NAME);
        args = String::from_utf8_lossy(&raw)
            .lines()
            .map(String::from)
            .collect();
    }
    let slug = args.first().cloned().unwrap_or_default();
    if !slug_ok(&slug) {
        return fail(
            &env,
            &format!("no item slug given (agentctl start {NAME} -- <slug>)"),
        );
    }
    let task = task_of(&slug);
    if task.is_empty() {
        return fail(&env, &format!("queue item {slug} has no task to read"));
    }
    let job = match job(&slug, &task) {
        Ok(j) => j,
        Err(w) => return fail(&env, &w),
    };
    let (host, dir) = match tools_host().and_then(|h| checkout(&job.repo).map(|d| (h, d))) {
        Ok(hd) => hd,
        Err(w) => return fail(&env, &w),
    };
    let inbox = crate::env_set("AGENTCTL_INBOX").map_or_else(
        || {
            agent_core::session::home()
                .join(".local/state/agentctl")
                .join(NAME)
        },
        std::path::PathBuf::from,
    );
    if fs::create_dir_all(&inbox).is_err() {
        return fail(&env, &format!("cannot create {}", inbox.display()));
    }
    let log = inbox.join(format!("{slug}.log"));
    let run = Run {
        proof: env,
        host,
        hosts: host_ssh::Env::from_env(),
        log,
    };
    let header = format!("deploy-step: {slug} on {} in {dir}: {}", run.host, job.step);
    tee(&mut File::create(&run.log).ok(), &header);
    deploy(&run, &slug, &dir, &job)
}

/// What the check run leaves to do: the recap hosts it left unapplied, what runs after it, the WORKED text and its exit.
struct Plan(Vec<Recap>, String, String, i32);

/// Runs the check when the job has one and plans the apply from its recap; Err is the exit of a failed run.
fn plan(run: &Run, dir: &str, job: &Job) -> Result<Plan, i32> {
    let host = &run.host;
    let log = run.log.display();
    let step = &job.step;
    // skipped: the recap hosts the check run left unapplied; apply: what runs after the check, none for "Roles: all".
    let mut skipped: Vec<Recap> = Vec::new();
    let mut apply = step.clone();
    let mut worked = step.clone();
    let mut rc = 0;
    if job.check {
        let check = format!("{step} --check --diff");
        rc = run.stream(dir, &check);
        let read = || recap(&fs::read_to_string(&run.log).unwrap_or_default());
        // ansible exits non-zero on a failed or unreachable host, so the recap, not the exit code, says which hosts.
        if job.check_only {
            let Some(hosts) = read() else {
                return Err(run.fail(&format!("the check run exited {rc} on {host} and printed no PLAY RECAP, so no host was read: {check} (output: {log})")));
            };
            skipped = hosts
                .into_iter()
                .filter(|h| h.changed + h.failed + h.unreachable > 0)
                .collect();
            apply.clear();
            worked = format!("check only, every host clean: {check}");
            if skipped.is_empty() && rc != 0 {
                return Err(run.fail(&format!("the check run exited {rc} on {host} though every recap host is clean: {check} (output: {log})")));
            }
        } else if rc != 0 {
            // One host down must not hold back the rest (ar-12110). Only on ansible's 2 (a host failed) or 4 (one
            // was unreachable), where every other host ran the whole play; on any other exit (8: a play broke off,
            // so a host's failed=0 does not mean it was checked) the recap is not trusted.
            let hosts = if rc == 2 || rc == 4 {
                read().unwrap_or_default()
            } else {
                Vec::new()
            };
            let (bad, good): (Vec<Recap>, Vec<Recap>) = hosts
                .into_iter()
                .partition(|h| h.failed + h.unreachable > 0 || !h.plain());
            skipped = bad;
            let passed: Vec<&str> = good.iter().map(|h| h.host.as_str()).collect();
            if skipped.is_empty() || passed.is_empty() {
                return Err(run.fail(&format!("the check run exited {rc} on {host}, so nothing was applied: {check} (output: {log})")));
            }
            apply = format!("{step} --limit {}", passed.join(","));
        }
    }
    Ok(Plan(skipped, apply, worked, rc))
}

/// The job from its live check on.
fn deploy(run: &Run, slug: &str, dir: &str, job: &Job) -> i32 {
    let host = &run.host;
    let stowed = matches!(
        agent_core::names::basename(&job.repo),
        ".dotfiles" | ".dotfiles-private"
    );
    let wt = format!("{}-deploy-{slug}", agent_core::names::basename(dir));
    let (rc, out) = if job.base.is_empty() || stowed {
        run.capture(LIVE, &[dir, &job.sha, &job.pull])
    } else {
        run.capture(LIVE_BASE, &[dir, &job.sha, &job.pull, &job.base, &wt])
    };
    let (head, last) = out.rsplit_once('\n').unwrap_or(("", out.as_str()));
    let (out, run_in) = match last.strip_prefix(RUN_IN).filter(|_| rc == 0) {
        Some(w) => (head.to_string(), Some(w.to_string())),
        None => (out.clone(), None),
    };
    if !out.is_empty() {
        // Also on success: the passes it waited on say why the step ran late.
        let mut f = run.append();
        for l in out.split('\n') {
            tee(&mut f, l);
        }
    }
    if rc != 0 {
        return run.fail(&format!(
            "the change is not live on {host}: {}",
            out.replace('\n', " ")
        ));
    }
    let Some(wt) = run_in else {
        return apply_step(run, slug, dir, job);
    };
    let code = apply_step(run, slug, &wt, job);
    let (rc, out) = run.capture(DROP_WT, &[dir, &wt]);
    if rc != 0 {
        eprintln!("deploy-step: the worktree {wt} stays on {host}: {out}");
    }
    code
}

/// The step itself in DIR, once its change is live: its check run when it has one, then the apply.
fn apply_step(run: &Run, slug: &str, dir: &str, job: &Job) -> i32 {
    let host = &run.host;
    let log = run.log.display();
    let step = &job.step;
    let Plan(skipped, apply, worked, rc) = match plan(run, dir, job) {
        Ok(p) => p,
        Err(code) => return code,
    };
    if !apply.is_empty() {
        let code = run.stream(dir, &apply);
        if code != 0 {
            return run.fail(&format!("exit {code} on {host}: {apply} (output: {log})"));
        }
    }
    if !skipped.is_empty() {
        let names: Vec<&str> = skipped.iter().map(|h| h.host.as_str()).collect();
        let lines: Vec<String> = skipped.iter().map(Recap::line).collect();
        let applied = if apply.is_empty() { "nothing" } else { &apply };
        return run.fail(&format!(
            "{} host(s) not clean in the check run (exit {rc}) on {host}, so {applied} was applied; a session applies them: {step} --limit {} (recap: {}; output: {log})",
            skipped.len(),
            names.join(","),
            lines.join("; ")
        ));
    }
    println!("deploy-step: WORKED: {worked}");
    if run.proof.name == NAME {
        proof::report(
            &run.proof,
            NAME,
            "WORKED",
            &format!("{slug}: {worked}"),
            &[],
        );
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filtered(input: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut f = DropDiff::default();
        let mut push = |s: &str| out.push(s.to_string());
        for l in input.lines() {
            f.line(l, &mut push);
        }
        f.finish(&mut push);
        out
    }

    #[test]
    fn after_deploy_line_reads() {
        let t = "do it\nkblack0610/.dotfiles#12 (merge abc123) left this step for once its change is live: make x\n";
        let j = job("s", t).unwrap();
        assert_eq!(
            (j.repo.as_str(), j.sha.as_str(), j.step.as_str()),
            ("kblack0610/.dotfiles", "abc123", "make x")
        );
        assert!(j.pull.contains("dotfiles-autopull"));
        let t = "o/r#1 (merge abc) left this step for once its change is live: y";
        assert!(job("s", t).unwrap().pull.contains("--ff-only"));
        assert!(job(
            "s",
            "o/r#1 (merge abc) left this step for once its change is live: "
        )
        .unwrap_err()
        .starts_with("unreadable step line"));
        assert!(job(
            "s",
            "o/r#1 (merge XYZ) left this step for once its change is live: y"
        )
        .is_err());
    }

    #[test]
    fn base_line_reads() {
        let t =
            "o/r#1 (merge abc) left this step for once its change is live: y\nBase: main\nprose";
        assert_eq!(job("s", t).unwrap().base, "main");
        let t = "o/r#1 (merge abc) left this step for once its change is live: y";
        assert_eq!(job("s", t).unwrap().base, "");
    }

    #[test]
    fn after_merge_line_reads() {
        let t = "o/r#3 (merge 0f) changed a b leaves this step for every merge that changes x/: run it\nCommand: ap site.yml\nRoles: all";
        let j = job("s", t).unwrap();
        assert_eq!(
            (j.repo.as_str(), j.sha.as_str(), j.step.as_str()),
            ("o/r", "0f", "ap site.yml")
        );
        assert!(j.check && j.check_only);
        let j = job(
            "s",
            "o/r#3 (merge 0f) changed a leaves this step for every merge that changes x/: run it",
        )
        .unwrap();
        assert_eq!(j.step, "run it");
        assert!(!j.check);
    }

    #[test]
    fn no_step_line_fails() {
        assert!(job("s", "nothing here")
            .unwrap_err()
            .contains("names no After deploy"));
    }

    #[test]
    fn recap_reads_the_last() {
        let log = "PLAY RECAP\nold : ok=1 failed=1\n\x1b[0;33mPLAY RECAP\x1b[0m\na : ok=2 changed=1 unreachable=0 failed=0\nb : ok=0 changed=0 unreachable=1 failed=0\n";
        let r = recap(log).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].line(), "a changed=1 failed=0 unreachable=0");
        assert_eq!(r[1].unreachable, 1);
        assert!(recap("no recap here").is_none());
    }

    #[test]
    fn diff_lines_drop() {
        let out = filtered("TASK [x]\n--- before\n+++ after\n@@ -1 +1 @@\n-old secret\n+new secret\n ctx\nok: [h]\n+outside\n");
        assert_eq!(
            out,
            vec![
                "TASK [x]",
                "--- before",
                "+++ after",
                "@@ -1 +1 @@",
                &format!("[3 {DROPPED}]"),
                "ok: [h]",
                &format!("[1 {DROPPED}]"),
            ]
        );
    }

    #[test]
    fn stray_escape_drops_and_lone_dashes_drop() {
        let out = filtered("a\x1b]x\n--- lone\nb\n");
        assert_eq!(out, vec![format!("[2 {DROPPED}]"), "b".to_string()]);
        assert_eq!(filtered("\x1b[1mkept\x1b[0m"), vec!["kept"]);
    }

    #[test]
    fn slugs() {
        assert!(slug_ok("after-deploy-42-x"));
        assert!(!slug_ok("-x") && !slug_ok("") && !slug_ok("A"));
    }
}
