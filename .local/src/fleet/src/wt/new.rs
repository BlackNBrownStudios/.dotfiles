//! `wt new`: cut a worktree off the repo a directory is in and open its tmux session. Ported from
//! worktree-new.sh (P7d, ar-12272): [`new`] (cmd_new, with the slot claim and the cut on a fleet
//! worker), [`prepare`] (wt_prepare, the slow half: fetch, then recycle or cut), [`pane`] (cmd_prepare,
//! the first pane of a session opened inside tmux), [`hold`] (wt_hold) and [`ensure_session`].
//!
//! The `wt` binary ([`super::cli`]) runs it, so the locks it takes are held as that run's pid, and the
//! server and the session's command are the run's too ([`Run`]), which the words set over the environment.
//! A pane runs the binary again as `wt _prepare`: a pane starts in the tmux server's environment.
//!
//! Network and checkout git calls run one at a time under `agent-core forge creds` (origin-repo.sh's
//! host_creds, which keeps its one home in bash), so the credentials never reach the session's
//! environment. A tree borrows the main checkout's crate builds with `deploy::stow::crate_borrow`.

use super::recycle::warn;
use super::run::Run;
use super::{repo, rows, slots, state};
use agent_core::conf::shell_quote;
use agent_core::forge::remote::git;
use agent_core::forge::remote::main_checkout;
use agent_core::paths::base_name;
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How many times a pick is retried when a reap took the picked slot's claim first: each lost race
/// is a different reap, which skips the claimed slot on the next pick (ar-11282).
/// mechanism: a bound on a retry loop over a race, no operator choice.
const CLAIM_TRIES: u32 = 3;

/// panel_die: warn, then the exit code 1 the caller returns.
fn die(run: &Run, msg: &str) -> i32 {
    warn(run, msg);
    1
}

/// A lock or claim this run holds until it drops: on every return, as the bash EXIT trap did. One
/// left by a run killed past its drop is taken over, as its pid is dead.
pub(super) struct Held {
    path: PathBuf,
    pid: String,
}

impl Held {
    /// The lock or claim at `path`, which `run` has just taken.
    pub(super) fn by(run: &Run, path: PathBuf) -> Held {
        Held {
            path,
            pid: run.pid.clone(),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        slots::unlock(&self.path, &self.pid);
    }
}

/// A tmux call on `$TMUX`'s server, not the run's: a message for the client that pressed the key.
fn tell_client(args: &[&str]) {
    let _ = fleet_base::status(
        Command::new("tmux")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
}

/// `<checkout>/.local/<rel>` of the checkout this binary is built in, else `rel`'s base name on PATH.
pub(super) fn local_tool(rel: &str) -> String {
    fleet_base::checkout::local()
        .map(|l| l.join(rel).display().to_string())
        .unwrap_or_else(|_| rel.rsplit('/').next().unwrap_or(rel).to_string())
}

/// `agent-core forge creds <cmd...>`: one command over this host's credentials
/// ([`crate::forge_pr::creds_env`]).
pub(super) fn creds(cmd: &[&str]) -> Command {
    let mut c = Command::new(local_tool("bin/agent-core"));
    c.args(["forge", "creds"]).args(cmd).stdin(Stdio::null());
    c
}

/// `agent-core forge fetch DIR SECS ARGS...` under [`creds`]: the one fetch (lock, retry, cause on stdout).
pub(super) fn fetch_cmd(main: &str, secs: &str, args: &[&str]) -> Command {
    let core = local_tool("bin/agent-core");
    let mut cmd = vec![core.as_str(), "forge", "fetch", main, secs];
    cmd.extend_from_slice(args);
    creds(&cmd)
}

/// Send a command's stdout to stderr: this verb's stdout is the session name it prints.
pub(super) fn to_stderr(c: &mut Command) -> &mut Command {
    if let Ok(fd) = std::io::stderr().as_fd().try_clone_to_owned() {
        c.stdout(Stdio::from(fd));
    }
    c
}

pub(super) fn ok(c: &mut Command) -> bool {
    fleet_base::status(c).is_ok_and(|s| s.success())
}

/// Where a new pane's command waits for the pane to read it ([`super::pane::pane_cmd`]).
fn cmd_dir() -> String {
    slots::lock_dir().join("cmd").display().to_string()
}

/// `new`'s parsed words.
struct Opts {
    dir: String,
    detach: bool,
    host: String,
    pin: String,
}

/// Parse `new`'s words; `--server` and `--claude` change the run the rest is given.
fn parse(run: &mut Run, args: &[&str]) -> Result<Opts, String> {
    let mut o = Opts {
        dir: fleet_base::env_set("PWD").unwrap_or_else(|| ".".into()),
        detach: false,
        host: String::new(),
        pin: String::new(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        // The value after `a`, else `need`; only -c takes an empty one, as the bash did.
        let mut val = |need: &str| match it.next() {
            Some(v) if !v.is_empty() || *a == "-c" || *a == "--cwd" => Ok(v.to_string()),
            _ => Err(need.to_string()),
        };
        match *a {
            "--base" => o.pin = val("--base needs a commit")?,
            "--host" => o.host = val("--host needs a fleet worker name")?,
            "-c" | "--cwd" => o.dir = val("-c needs a directory")?,
            "--server" => {
                // The session goes to that server, not the caller's, so take the outside-tmux
                // path: prepare here, then create the session detached.
                run.server = Some(val("--server needs a tmux server name")?);
                run.in_tmux = false;
            }
            "-d" | "--detach" => o.detach = true,
            "--claude" => run.new_cmd = "claude-acct run".into(),
            other => return Err(format!("new: unknown arg: {other}")),
        }
    }
    Ok(o)
}

/// The main checkout of the repo `dir` is in. tmux reports a pane whose directory was deleted as
/// `<path> (deleted)`, which is how Linux reads /proc/<pid>/cwd. `new` only needs the REPO, so the
/// same path re-created is as good as the original; if nothing is there now, say so rather than
/// "not a directory".
fn main_of(dir: &str) -> Result<String, String> {
    let dir = match dir.strip_suffix(" (deleted)") {
        Some(d) if !Path::new(d).is_dir() => {
            return Err(format!(
                "this pane's directory was deleted: {d} (cd into the repo and retry)"
            ))
        }
        Some(d) => d,
        None => dir,
    };
    if !Path::new(dir).is_dir() {
        return Err(format!("not a directory: {dir}"));
    }
    main_checkout(dir)
        .map(|m| m.display().to_string())
        .ok_or_else(|| format!("not inside a git repository: {dir}"))
}

/// The slot this run takes: `(n, recycle, name)` and the claim that holds it until it drops.
struct Slot {
    n: String,
    recycle: bool,
    name: String,
    _claim: Held,
}

/// Pick and claim a slot of `repo`. It is chosen BEFORE the fetch, against the trunk already on disk:
/// that is what makes landing instant. Safe, because the trunk only moves forward: a worktree landed
/// on the old tip is landed on the new one. The claim holds it and the repo lock goes, so the fetch
/// holds no other `wt new`. A reap that took the picked slot's claim keeps it, so pick again.
fn claim(run: &Run, repo: &str, main: &str) -> Result<Slot, String> {
    let def = repo::default_branch(main)
        .ok_or_else(|| format!("cannot resolve the default branch of {main}"))?;
    if repo::base_ref(main, &def).is_none() {
        return Err(format!("no {def} in {main} to branch from"));
    }
    let cands = slots::candidates(run, repo, main);
    let lock = slots::repo_lock_path(repo);
    if !slots::lock(&lock, &run.pid) {
        return Err(format!("already preparing a worktree for {repo}"));
    }
    let _lock = Held::by(run, lock);
    for _ in 0..CLAIM_TRIES {
        let (n, recycle) = slots::next_slot(run, repo, main, &cands);
        let name = format!("{repo}-agent-{n}");
        if slots::slot_take(&name, &run.pid) {
            let _claim = Held::by(run, slots::claim_path(&name));
            return Ok(Slot {
                n: n.to_string(),
                recycle,
                name,
                _claim,
            });
        }
    }
    Err(format!(
        "could not claim a {repo} slot: a reap held each one picked"
    ))
}

/// `new [-c <dir>] [--server <name>] [--detach] [--claude] [--host <worker>] [--base <commit>]`.
pub fn new(mut run: Run, args: &[&str]) -> i32 {
    match run_new(&mut run, args) {
        Ok(()) => 0,
        Err(m) if m.is_empty() => 1,
        Err(m) => die(&run, &m),
    }
}

/// [`new`]'s body: an error is the line to warn, empty when [`prepare`] already warned it.
fn run_new(run: &mut Run, args: &[&str]) -> Result<(), String> {
    let o = parse(run, args)?;
    if !o.host.is_empty() {
        return remote(run, &o.host, &o.dir, &o.pin);
    }
    let main = main_of(&o.dir)?;
    let repo = state::session_name(&main);
    run.use_world("");
    // Prefix+F runs this with its output thrown away, so until the session exists the status line
    // is the only place to say anything.
    if run.in_tmux {
        let msg = format!("wt: finding a free {repo} slot...");
        tell_client(&["display-message", "-d", "20000", &msg]);
    }
    let slot = claim(run, &repo, &main)?;
    let path = format!("{}/{}", rows::root(), slot.name);
    if run.in_tmux {
        return open_in_tmux(run, &main, &path, &slot, &o);
    }
    let kind = if slot.recycle { "recycle" } else { "fresh" };
    if !prepare(run, &main, &path, &slot.n, kind, &o.pin) {
        return Err(String::new());
    }
    if !ensure_session(run, &slot.name, &path) {
        return Err(format!("could not create session {}", slot.name));
    }
    println!("{}", slot.name);
    if !o.detach && super::pane::focus(run, &slot.name) != 0 {
        return Err(String::new());
    }
    Ok(())
}

/// In tmux: create the session now, running the slow half in its first pane, and go there. Doing
/// that work in the background first meant ~20 s of nothing, then a switch-client that yanked you
/// out of wherever you had gone since. From here the live session claims the slot (next_slot skips
/// any slot with one), so the claim goes on return and a second press takes the NEXT slot.
fn open_in_tmux(run: &Run, main: &str, path: &str, slot: &Slot, o: &Opts) -> Result<(), String> {
    let (name, kind) = (&slot.name, if slot.recycle { "recycle" } else { "fresh" });
    tell_client(&["display-message", &format!("wt: {kind} {name}, opening it")]);
    let start = if slot.recycle { path } else { main };
    // The run's command rides as an argument: the pane gets the SERVER's environment, not ours, and
    // `new-session -e` would leave it in the session's, where every later window inherits it.
    // The argument is its `wt run` (pane_cmd), never the command itself, which can pass tmux's limit.
    let (cmd, file) =
        staged(&run.new_cmd).map_err(|_| format!("could not stage the pane command for {name}"))?;
    let me =
        fleet_base::checkout::own_exe().map_or_else(|_| "wt".into(), |p| p.display().to_string());
    let words: [&str; 8] = [&me, "_prepare", main, path, &slot.n, kind, &cmd, &o.pin];
    let line: String = words.iter().map(|w| shell_quote(w) + " ").collect();
    if !ok(state::tmux(run, None).args([
        "new-session",
        "-ds",
        name.as_str(),
        "-c",
        start,
        line.as_str(),
    ])) {
        if !file.is_empty() {
            let _ = std::fs::remove_file(&file);
        }
        return Err(format!("could not create session {name}"));
    }
    println!("{name}");
    if !o.detach {
        super::pane::focus(run, name);
    }
    Ok(())
}

/// `cmd` staged for a new pane: `(run, file)`, both empty for an empty command.
fn staged(cmd: &str) -> std::io::Result<(String, String)> {
    if cmd.is_empty() {
        return Ok((String::new(), String::new()));
    }
    super::pane::pane_cmd(cmd, &cmd_dir())
}

/// `new` on a fleet worker: the same verb runs there over ssh (`fleet-host-run`), detached (a remote
/// session has no client here to focus), on the same tmux server, with the run's command passed as
/// `WT_NEW_CMD`. `dir` is a path on the worker; `pin` is `--base`, which the worker's own fetch must
/// reach. Prints the session name the worker printed.
fn remote(run: &Run, host: &str, dir: &str, pin: &str) -> Result<(), String> {
    let mut c = Command::new(fleet_store::hosts::host_run());
    let env = format!("WT_NEW_CMD={}", run.new_cmd);
    c.args([host, env.as_str(), "wt", "new", "--detach", "-c", dir]);
    if !pin.is_empty() {
        c.args(["--base", pin]);
    }
    if let Some(s) = &run.server {
        c.args(["--server", s.as_str()]);
    }
    c.stderr(Stdio::inherit());
    match fleet_base::output(&mut c) {
        Ok(o) if o.status.success() => {
            let out = String::from_utf8_lossy(&o.stdout);
            let name = out.trim_end_matches('\n').rsplit('\n').next().unwrap_or("");
            println!("{name}");
            Ok(())
        }
        _ => Err(format!("could not open a session on {host}")),
    }
}

/// panel_ensure_session, plus the one thing it cannot do: a session for `name` rooted in `dir`,
/// running the run's command (through its staged file) when one is set. True when it exists after.
pub fn ensure_session(run: &Run, name: &str, dir: &str) -> bool {
    // Through `output`, the call seam a test scripts.
    let asked = |c: &mut Command| fleet_base::output(c).is_ok_and(|o| o.status.success());
    if asked(state::tmux(run, None).args(["has-session", "-t", format!("={name}").as_str()])) {
        return true;
    }
    let Ok((cmd, file)) = staged(&run.new_cmd) else {
        return false;
    };
    let mut c = state::tmux(run, None);
    c.args(["new-session", "-ds", name, "-c", dir]);
    if !cmd.is_empty() {
        c.arg(&cmd);
    }
    if asked(&mut c) {
        return true;
    }
    if !file.is_empty() {
        let _ = std::fs::remove_file(&file);
    }
    false
}

/// The reason of wt's own git lock. Git prints it beside its own hint to unlock, so it is what the
/// reader of a refusal acts on; [`state::foreign_lock`] tells wt's by the words before its colon.
pub(crate) const HOLD_REASON: &str =
    "held by wt: wt done or wt reap frees it and refuses a live session; do not unlock it or use -f -f";

/// Git-lock a worktree, so that only `reap` can remove it.
///
/// A reap reason binds only the callers that ask it. On 2026-11-06 a session cleaning up after its
/// finished run typed `git worktree remove` on dotfiles-agent-4, 57 s after dispatch had re-cut that
/// slot for another session; the tree was clean, so git let it go. A lock is the one check git makes
/// itself, so it binds every harness, the WorktreeRemove hook and any script: `remove`, `remove
/// --force` and `move` refuse, and `prune` skips it. Only `rm -rf` and `remove -f -f` get past, and
/// next_slot clears what those leave.
pub fn hold(run: &Run, path: &str) {
    let mut c = agent_core::forge::remote::git_cmd(
        path,
        &["worktree", "lock", "--reason", HOLD_REASON, path],
    );
    c.stdin(Stdio::null());
    let Ok(o) = fleet_base::output(&mut c) else {
        return warn(
            run,
            &format!(
                "could not lock {}: git did not run",
                base_name(Path::new(path))
            ),
        );
    };
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    if !o.status.success() && !out.contains("already locked") {
        warn(
            run,
            &format!(
                "could not lock {}: {}",
                base_name(Path::new(path)),
                out.trim_end()
            ),
        );
    }
}

/// The slow half of `new`: fetch, then start a new branch at the trunk, or at `pin` when one is
/// given (`new --base`: it must exist after the fetch, else the cut fails rather than falling back to
/// the trunk), by resetting the idle worktree in place (`recycle`) or cutting a fresh one. False,
/// with the reason warned, when it fails.
pub fn prepare(run: &Run, main: &str, path: &str, n: &str, kind: &str, pin: &str) -> bool {
    fetch(run, main);
    // A recycle's checkout runs the tree's hooks, and a `pin` cut before ar-13148 has dotfiles'
    // post-checkout as a link to the tree's own fleet-shepherd build, so its builds are brought
    // current before it (ar-11282).
    if kind == "recycle" {
        borrow(run, main, path);
    }
    if let Err(m) = base_of(main, pin).and_then(|base| cut(run, main, path, n, kind, &base)) {
        warn(run, &m);
        return false;
    }
    link_vendor(run, main, path);
    borrow(run, main, path);
    hold(run, path);
    true
}

/// A tracked link into a crate's build (dotfiles' .local/bin/agent-queue) dangles until the crate is
/// built, so the tree borrows the main checkout's build, which dotfiles-autopull keeps current
/// (ar-8514). A build that will not run there is warned, never fatal.
fn borrow(run: &Run, main: &str, path: &str) {
    if !crate::deploy::stow::crate_borrow(Path::new(main), Path::new(path)) {
        warn(run, &format!(
            "a crate build named above does not run in {}; cargo build --release in its crate builds it",
            base_name(Path::new(path))
        ));
    }
}

/// The cause a failed `agent-core forge fetch` printed, as ` (<cause>)`, empty when it said none.
pub(super) fn cause(r: std::io::Result<std::process::Output>) -> String {
    let cause = r
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|e| e.to_string());
    if cause.is_empty() {
        cause
    } else {
        format!(" ({cause})")
    }
}

/// Fetch the trunk remote over this host's credentials. Best-effort: an offline machine still gets
/// a worktree, just off the last-known trunk.
fn fetch(run: &Run, main: &str) {
    let remote = repo::trunk_remote(main);
    match fleet_base::output(fetch_cmd(main, "0", &[&remote]).stderr(Stdio::inherit())) {
        Ok(o) if o.status.success() => {}
        r => warn(
            run,
            &format!("fetch failed{}; cutting off the local trunk", cause(r)),
        ),
    }
}

/// The commit a new branch starts at: `pin` when given (it must name a commit after the fetch),
/// else the trunk.
fn base_of(main: &str, pin: &str) -> Result<String, String> {
    if pin.is_empty() {
        let def = repo::default_branch(main)
            .ok_or_else(|| format!("cannot resolve the default branch of {main}"))?;
        return repo::base_ref(main, &def)
            .ok_or_else(|| format!("no {def} in {main} to branch from"));
    }
    let spec = format!("{pin}^{{commit}}");
    match git(main, &["rev-parse", "--verify", "--quiet", &spec]) {
        Some(b) if !b.is_empty() => Ok(b),
        _ => Err(format!(
            "--base {pin} is no commit in {main} after the fetch"
        )),
    }
}

/// Reset the idle tree at `path` onto `base` (`recycle`), or cut a fresh one there.
fn cut(run: &Run, main: &str, path: &str, n: &str, kind: &str, base: &str) -> Result<(), String> {
    if kind == "recycle" {
        // Under the host's credentials, as `wt _recycle`: `agent-core wt prepare` reaches here too.
        let wt = local_tool("bin/wt");
        if !ok(run.hand_to(&mut creds(&[&wt, "_recycle", path, n, base]))) {
            return Err(format!("could not reset idle worktree {path} onto {base}"));
        }
        warn(
            run,
            &format!(
                "reusing idle {}, reset onto {base}",
                base_name(Path::new(path))
            ),
        );
        return Ok(());
    }
    let root = rows::root();
    std::fs::create_dir_all(&root).map_err(|_| format!("cannot create {root}"))?;
    let branch = repo::branch_name(main, n, &repo::stamp_now());
    let add: [&str; 9] = [
        "git", "-C", main, "worktree", "add", path, "-b", &branch, base,
    ];
    if !ok(to_stderr(run.hand_to(&mut creds(&add)))) {
        return Err(format!("git worktree add failed: {path}"));
    }
    // A fresh tree leaves its submodules to the repo's own setup, which needs a working URL.
    repo::heal_submodule_urls(path);
    Ok(())
}

/// Link the tree's tests/vendor (bats and its helpers, git-ignored, cloned once into the main checkout
/// by `make -C tests bootstrap`) to the main checkout's, so tests/run-bats.sh runs there with no search.
/// Sessions in trees without it hunted for bats with `find /` (109 hand-methods denies in 7 days to
/// 2026-11-23). Nothing to do when the main checkout has none, the tree has one already, or the repo
/// does not ignore the path (a link would be dirt).
fn link_vendor(run: &Run, main: &str, path: &str) {
    let src = Path::new(main).join("tests/vendor");
    let v = Path::new(path).join("tests/vendor");
    if !src.is_dir()
        || !Path::new(path).join("tests").is_dir()
        || v.symlink_metadata().is_ok()
        || !super::git_ok(path, &["check-ignore", "-q", "tests/vendor"])
    {
        return;
    }
    if std::os::unix::fs::symlink(&src, &v).is_err() {
        warn(
            run,
            &format!("could not link {} to {}", v.display(), src.display()),
        );
    }
}

/// `wt _prepare <main> <path> <n> <kind> [<cmd>] [<commit>]`: the first pane of a session `new` opened
/// inside tmux. Not for typing: it does [`prepare`] in the foreground, then BECOMES the pane's command
/// (`new`'s own, [`Run::new_cmd`]) or shell: in the worktree on success, in the main checkout on failure with the
/// error left on screen.
pub fn pane(run: &Run, main: &str, path: &str, n: &str, kind: &str, cmd: &str, pin: &str) -> i32 {
    let what = if kind == "recycle" {
        format!("reusing idle {}", base_name(Path::new(path)))
    } else {
        format!("cutting {}", base_name(Path::new(path)))
    };
    let c = rows::Palette::get();
    let off = c.off;
    println!("{}wt: {what}, fetching and checking out...{off}", c.dim);
    let shell = fleet_base::env_set("SHELL").unwrap_or_else(|| "/bin/sh".into());
    let mut sh = Command::new(&shell);
    if prepare(run, main, path, n, kind, pin) {
        println!("{}wt: ready.{off}", c.green);
        if std::env::set_current_dir(path).is_err() {
            return 1;
        }
        if cmd.is_empty() {
            sh.arg("-l");
        } else {
            sh.args(["-c", cmd]);
        }
    } else {
        println!(
            "\n{}wt: {what} FAILED, see above. This shell is in {main}.{off}",
            c.red
        );
        if std::env::set_current_dir(main).is_err() {
            return 1;
        }
        sh.arg("-l");
    }
    eprintln!("wt: {shell}: {}", sh.exec());
    126
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn the_words_of_new_go_over_what_the_run_started_with() {
        let mut run = Run {
            in_tmux: true,
            new_cmd: "theirs".into(),
            ..Run::default()
        };
        let o = parse(&mut run, &["--detach", "-c", "/r"]).unwrap();
        assert!(o.detach && o.dir == "/r");
        assert!(run.in_tmux && run.server.is_none() && run.new_cmd == "theirs");
        parse(&mut run, &["--server", "lab", "--claude"]).unwrap();
        assert_eq!(run.server.as_deref(), Some("lab"));
        assert!(!run.in_tmux, "its session is not the caller's");
        assert_eq!(run.new_cmd, "claude-acct run");
        assert!(parse(&mut run, &["--server"]).is_err());
    }

    /// Neither value is in this process's environment: the worker is told both in words.
    #[test]
    fn a_worker_is_told_the_runs_command_and_server() {
        let s = Script::new();
        s.env("WT_SERVER", "")
            .env("WT_NEW_CMD", "")
            .ok(" new ", "repo-agent-3\n");
        let run = Run {
            server: Some("lab".into()),
            new_cmd: "claude-acct run".into(),
            ..Run::default()
        };
        remote(&run, "hp-victus", "/r", "abc").unwrap();
        let log = s.log().join("\n");
        assert!(
            log.contains("hp-victus WT_NEW_CMD=claude-acct run wt new --detach -c /r --base abc --server lab"),
            "{log}"
        );
    }

    #[test]
    fn a_session_opens_on_the_runs_server() {
        let s = Script::new();
        s.env("WT_SERVER", "")
            .on("has-session", 1, "", "")
            .ok("new-session", "");
        let run = Run {
            server: Some("lab".into()),
            ..Run::default()
        };
        assert!(ensure_session(&run, "repo-agent-1", "/r"));
        assert_eq!(s.count("tmux -L lab new-session -ds repo-agent-1 -c /r"), 1);
    }
}
