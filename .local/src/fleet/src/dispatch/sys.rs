//! What the native verbs reach outside the store: the paths the bash entry sets (each the
//! environment's `DISPATCH_*` value, else the entry's default), and the programs it runs.
//! A path keeps its bash home until the entry goes (P239): the entry and
//! these defaults name the same files. adopt-prs and validate reach the dispatch journal
//! (logline) and the forge reads of `forge_pr`, run in process over
//! dispatch's project map, each the way their bash reached it. Every queue call runs in this process
//! (`queue`), as every landing does (land/landing.rs).

use crate::ask::sys::{run, Opt, Ran};
use fleet_base::json::{self, Value};
use fleet_base::kept::Call;
use fleet_store::planlinks::{Commands, Feeds};
use fleet_store::queue::moveverbs::Ends;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TOOL: &str = "fleet-dispatch";
pub(crate) const EX_CONFIG: i32 = 78; // mechanism: sysexits, a conf that is missing or lost a key

/// The systemd-run options that run a command as given in a transient user scope, collected when it ends.
pub(crate) const USER_SCOPE: [&str; 5] = [
    "--user",
    "--scope",
    "--expand-environment=no",
    "--quiet",
    "--collect",
];

/// `argv` set up to outlive this process: a child that can (a tmux server, a pull, a worktree's
/// session) runs in a systemd scope of its own when this runs in a unit, whose cgroup is killed when
/// it stops, with --collect so a scope a stop failed is not left behind (ar-6516). It keeps no
/// TMPDIR inside the unit's RuntimeDirectory, which systemd removes with the unit (ar-8416), and
/// nothing a start was told (START_*): a new server hands its env to every later pane. The pass's
/// ssh bound reaches only a `--host` call, whose ssh is the one a wedged worker hangs. Rust opens
/// every file close-on-exec, and every descriptor above stderr this process was handed (a caller's
/// `exec 7>lock`) is marked close-on-exec in the child before it execs, so no lock goes with it.
pub(crate) fn no_inherit(argv: &[&str]) -> Command {
    let mut cmd = match fleet_base::env_set("INVOCATION_ID") {
        Some(_) => {
            let mut c = Command::new("systemd-run");
            c.args(USER_SCOPE);
            c.args(argv);
            c
        }
        None => {
            let mut c = Command::new(argv.first().copied().unwrap_or("false"));
            c.args(argv.iter().skip(1));
            c
        }
    };
    for name in ["START_ORIGIN", "START_VERDICT", "START_PULL"] {
        cmd.env_remove(name);
    }
    if !argv.contains(&"--host") {
        cmd.env_remove("FLEET_SSH_DEADLINE")
            .env_remove("FLEET_SSH_WEDGED_DIR");
    }
    if let Some(runtime) = fleet_base::env_set("RUNTIME_DIRECTORY") {
        let tmp = fleet_base::env_set("TMPDIR").unwrap_or_default();
        let inside = |d: &str| !d.is_empty() && Path::new(&tmp).starts_with(d);
        if runtime.split(':').any(inside) {
            cmd.env_remove("TMPDIR");
        }
        cmd.env_remove("RUNTIME_DIRECTORY");
    }
    // SAFETY: the hook makes only async-signal-safe calls and allocates nothing, as a pre_exec hook
    // between fork and exec must.
    unsafe {
        cmd.pre_exec(|| {
            cloexec_from(3);
            Ok(())
        });
    }
    cmd
}

/// Marks every descriptor from `first` up close-on-exec: one close_range call on Linux.
#[cfg(target_os = "linux")]
unsafe fn cloexec_from(first: u32) {
    unsafe extern "C" {
        fn close_range(first: u32, last: u32, flags: i32) -> i32;
    }
    const CLOSE_RANGE_CLOEXEC: i32 = 4; // mechanism: the kernel's flag bit, linux/close_range.h

    // SAFETY: close_range takes integers only, and with this flag it closes nothing before the exec.
    unsafe { close_range(first, u32::MAX, CLOSE_RANGE_CLOEXEC) };
}

/// Marks every descriptor from `first` up close-on-exec: macOS has no close_range, so fcntl on each
/// descriptor under the table size.
#[cfg(not(target_os = "linux"))]
unsafe fn cloexec_from(first: u32) {
    unsafe extern "C" {
        fn getdtablesize() -> i32;
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    const F_SETFD: i32 = 2; // mechanism: POSIX fcntl.h
    const FD_CLOEXEC: i32 = 1; // mechanism: POSIX fcntl.h

    // SAFETY: getdtablesize takes nothing and cannot fail.
    let end = unsafe { getdtablesize() };
    for fd in first as i32..end {
        // SAFETY: F_SETFD on an fd number only sets its flag; a closed number returns EBADF.
        unsafe { fcntl(fd, F_SETFD, FD_CLOEXEC) };
    }
}

fn under_home(rel: &str) -> String {
    agent_core::session::home().join(rel).display().to_string()
}

pub(super) fn or_home(name: &str, rel: &str) -> String {
    fleet_base::env_set(name).unwrap_or_else(|| under_home(rel))
}

/// `${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}`: this machine's dispatch state.
pub(super) fn state() -> String {
    or_home("FLEET_DISPATCH_STATE", ".local/state/agentctl/dispatch")
}

/// The files a run's end is read from, as `item_end` reads them.
pub struct EndPaths {
    pub harnesses: String,
    pub run_types: String,
    /// A glob (`$HOME/.claude*/projects`): every account's transcripts.
    pub claude_projects: String,
    pub codex_sessions: String,
    pub codex_jq: String,
    pub oc_db: String,
    pub oc_jq: String,
    pub agy_runs: String,
    pub agy_jq: String,
}

impl EndPaths {
    pub fn from_env() -> EndPaths {
        EndPaths {
            harnesses: harnesses(),
            run_types: run_types(),
            claude_projects: or_home("DISPATCH_CLAUDE_PROJECTS", ".claude*/projects"),
            codex_sessions: or_home("DISPATCH_CODEX_SESSIONS", ".codex/sessions"),
            codex_jq: under_home(".local/lib/codex-rollout.jq"),
            oc_db: or_home("DISPATCH_OPENCODE_DB", ".local/share/opencode/opencode.db"),
            oc_jq: or_home(
                "DISPATCH_OPENCODE_SESSION_JQ",
                ".local/lib/opencode-session.jq",
            ),
            agy_runs: agy_runs(),
            agy_jq: or_home("DISPATCH_AGY_RESULT_JQ", ".local/lib/agy-result.jq"),
        }
    }
}

/// HARNESSES: the gateway harness map.
pub fn harnesses() -> String {
    or_home("DISPATCH_HARNESSES", ".config/agentctl/harnesses.json")
}

/// DISPATCH_AGY_RUNS: each agy run's log (agent-agy), srt settings and tmp.
pub fn agy_runs() -> String {
    fleet_base::env_set("DISPATCH_AGY_RUNS").unwrap_or_else(|| {
        agent_core::store::path("agy")
            .join("runs")
            .display()
            .to_string()
    })
}

/// DISPATCH_RUN_TYPES: the run-type profiles, the checkout's own file by default (fleet-dispatch sets the same).
pub fn run_types() -> String {
    fleet_base::env_set("DISPATCH_RUN_TYPES").unwrap_or_else(|| {
        fleet_base::checkout::local()
            .map(|l| l.join("../.config/fleet-dispatch/run-types.json"))
            .unwrap_or_default()
            .display()
            .to_string()
    })
}

/// lib/end-reasons.conf, the one copy of the end lists, beside this checkout's bash.
pub(crate) fn end_lists() -> Result<Ends, String> {
    let p = fleet_base::checkout::local()?.join("lib/end-reasons.conf");
    std::fs::read_to_string(&p)
        .map(|t| Ends::parse(&t))
        .map_err(|e| format!("cannot read {}: {e}", p.display()))
}

pub use agent_core::store::dispatch_dir as dir;

/// LANE_CACHE: the lane verdict of each item no source could take, `$DIR/lane-cache` (held.rs).
pub fn lane_cache() -> String {
    fleet_base::env_set("LANE_CACHE")
        .unwrap_or_else(|| dir().join("lane-cache").display().to_string())
}

/// ITEM_SKIPS: the gate each held queue item last had a skipped event for (core.sh item_skip).
pub fn item_skips() -> String {
    fleet_base::env_set("ITEM_SKIPS").unwrap_or_else(|| format!("{}/item-skips.tsv", state()))
}

/// DISPATCH_GRANT_CACHE: the forge bot's grant on each checkout, as the last probe read them
/// (grants.rs), this machine's.
pub fn grant_cache() -> String {
    or_home("DISPATCH_GRANT_CACHE", ".cache/fleet-dispatch/bot-grants")
}

/// DISPATCH_TRAINEE_REPOS: the checkouts a trainee may work in, space-separated. Its provider is a
/// free one that sees the row and the repo, so the public dotfiles checkout alone (dotfiles-repos.sh
/// PUB: `$DOTFILES`, else `~/.dotfiles`).
pub fn trainee_repos() -> String {
    fleet_base::env_set("DISPATCH_TRAINEE_REPOS")
        .unwrap_or_else(|| or_home("DOTFILES", ".dotfiles"))
}

/// PROVIDER_ENDS: the provider-ends ledger provider_hold_scan writes.
pub fn provider_ends() -> String {
    format!("{}/provider-ends.tsv", state())
}

/// LANE_RUNS and LANE_EVENTS: model-lane's run log and its demote events.
pub fn lane_log(name: &str, file: &str) -> String {
    fleet_base::env_set(name).unwrap_or_else(|| {
        agent_core::store::path("model-lane")
            .join(file)
            .display()
            .to_string()
    })
}

/// `$(words 2>/dev/null)`: the child's stdout, its trailing newlines cut, and its exit.
pub fn read(words: &[&str], stdin: Option<&str>) -> Ran {
    let mut r = run(
        words,
        &Opt {
            stdin,
            ..Opt::quiet()
        },
    );
    r.out.truncate(r.out.trim_end_matches('\n').len());
    r
}

/// `words >/dev/null`: the child's exit, its stderr shown.
pub fn quiet(words: &[&str]) -> i32 {
    run(
        words,
        &Opt {
            mute: true,
            ..Opt::default()
        },
    )
    .code
}

/// `notes ptask <board> --owner agent retire --origin fleet-dispatch --within <within> --keep <keep...>`, with
/// `--dry-run` when `dry`: closes each open row of ours whose cause is under `within` and not kept.
pub fn retire_words<'a>(
    board: &'a str,
    within: &'a str,
    keep: &'a [String],
    dry: bool,
) -> Vec<&'a str> {
    let mut w = vec![
        "notes",
        "ptask",
        board,
        "--owner",
        "agent",
        "retire",
        "--origin",
        "fleet-dispatch",
        "--within",
        within,
        "--keep",
    ];
    w.extend(keep.iter().map(String::as_str));
    if dry {
        w.push("--dry-run");
    }
    w
}

/// `words`: the child's exit, what it prints shown.
pub fn shown(words: &[&str]) -> i32 {
    let r = run(words, &Opt::default());
    if !r.out.is_empty() {
        use std::io::Write;
        let _ = std::io::stdout().write_all(r.out.as_bytes());
    }
    r.code
}

/// This fleet-dispatch's own file, to run one of its store ops in a child, as the bash ran
/// `$SPLIT_BIN/fleet-dispatch`: a sandbox (CI's, a test's) has none on PATH, and a stowed one may be
/// another build. The PATH copy only once a deploy removed this one.
pub fn own_tool() -> String {
    fleet_base::checkout::own_exe()
        .map_or_else(|_| TOOL.to_string(), |p| p.to_string_lossy().into_owned())
}

/// logline: one journal line under fleet-dispatch's tag; a logger that fails drops it, as the
/// bash's `|| :` did.
/// The systemd-run words that start CMD in the transient user unit UNIT, collected when it ends, from `/`, with this
/// PATH and each `NAME=value` of ENV: it returns once started and outlives the pass's oneshot cgroup, and a second
/// start while UNIT runs fails.
pub fn unit_words(unit: &str, env: &[String], cmd: &[&str]) -> Vec<String> {
    let mut w: Vec<String> = [
        "systemd-run",
        "--user",
        &format!("--unit={unit}"),
        "--collect",
        "--quiet",
    ]
    .map(String::from)
    .into();
    w.push("--property=WorkingDirectory=/".into());
    w.push(format!(
        "--setenv=PATH={}",
        std::env::var("PATH").unwrap_or_default()
    ));
    w.extend(env.iter().map(|e| format!("--setenv={e}")));
    w.push("--".into());
    w.extend(cmd.iter().map(|c| c.to_string()));
    w
}

pub fn logline(msg: &str) {
    run(&["logger", "-t", TOOL, "--", msg], &Opt::silent());
}

/// `claude-acct <args>`, run in this process: its exit and both streams.
pub fn acct(args: &[&str]) -> Ran {
    call_ran(crate::acct::TOOL.call(args))
}

/// `agent-queue <args>`, run in this process and not started yet.
pub fn queue(args: &[&str]) -> Call {
    fleet_store::queue::TOOL.call(args)
}

/// What a call left, both streams kept, as a child's.
pub fn call_ran(call: Call) -> Ran {
    let r = call.run();
    Ran {
        code: r.rc,
        out: r.out,
        err: r.err,
    }
}

/// `$(agent-queue <args> 2>/dev/null)`: its stdout, the trailing newlines cut, and its exit.
pub fn queue_read(args: &[&str]) -> Ran {
    let mut r = call_ran(queue(args));
    r.out.truncate(r.out.trim_end_matches('\n').len());
    r
}

/// The items of one `agent-queue list --json`, None when the list was not read whole.
pub fn queue_items(args: &[&str]) -> Option<Vec<Value>> {
    let r = queue_read(args);
    json::slurp(&r.out, "agent-queue list")
        .ok()
        .filter(|_| r.ok())
}

/// `notes board --json`, or its rows `ids` whatever version or state they are in; None when it was not read.
pub fn board(ids: &[String]) -> Option<Value> {
    json::parse(&Commands.board(&fleet_store::planlinks::by_id(ids))?)
}

/// `agent-queue <args> >/dev/null`: its exit, its stderr shown.
pub fn queue_quiet(call: Call) -> i32 {
    call.run_shown().rc
}

/// `agent-queue move <slug> done --status cancelled --why <why>`, its stdout dropped: the exit.
pub fn cancel_item(slug: &str, why: &str) -> i32 {
    queue_quiet(queue(&[
        "move",
        slug,
        "done",
        "--status",
        "cancelled",
        "--why",
        why,
    ]))
}

/// `agent-queue show <slug> --json`: the item, None when the queue has none or answers no JSON.
pub fn show(slug: &str) -> Option<Value> {
    let r = queue_read(&["show", slug, "--json"]);
    if !r.ok() {
        return None;
    }
    json::parse(&r.out)
}

/// `agent-queue show <slug> --json --sizes`: the item with the size of the board row it
/// works (a trainee row's may live on its board row alone), None as `show` is.
pub fn show_sized(slug: &str) -> Option<Value> {
    let r = queue_read(&["show", slug, "--json", "--sizes"]);
    json::parse(&r.out).filter(|_| r.ok())
}

/// item_state: the item's state, empty when the queue has no such item.
pub fn item_state(slug: &str) -> String {
    show(slug)
        .map(|it| crate::dispatch::key_text(&it, "state"))
        .unwrap_or_default()
}

/// The last line a failed child printed, as `${out##*$'\n'}` reads its `2>&1`: stderr's when it
/// said anything there, else stdout's.
pub fn last_line(r: &Ran) -> String {
    let text = if r.err.trim().is_empty() {
        &r.out
    } else {
        &r.err
    };
    let text = text.trim_end_matches('\n');
    text.rsplit('\n').next().unwrap_or("").to_string()
}

/// The project map dispatch reads (the entry's DISPATCH_PROJECT_MAP): `$DISPATCH_PROJECT_MAP`,
/// else `$PROJECT_MAP_FILE` (`agent-core project map-file`), else the stowed one.
pub fn map_path() -> PathBuf {
    let set = |k: &str| fleet_base::env_set(k).map(PathBuf::from);
    set("DISPATCH_PROJECT_MAP")
        .or_else(|| set("PROJECT_MAP_FILE"))
        .unwrap_or_else(|| {
            agent_core::session::home().join(".config/shared-hooks/project-map.json")
        })
}

/// The project map (project-map.json), null when unreadable.
pub(crate) fn project_map() -> fleet_base::json::Value {
    let text = std::fs::read_to_string(map_path()).unwrap_or_default();
    fleet_base::json::parse(&text).unwrap_or(fleet_base::json::Value::Null)
}

/// The project's checkout (`agent-core project repo-path`), None when the map names none.
pub(super) fn checkout(project: &str) -> Option<String> {
    Some(super::trainee_gate::repo_path(&project_map(), project)).filter(|d| !d.is_empty())
}

/// `agent-core forge <words>` in process, over dispatch's map. `loud` passes its stderr on, which
/// only the files read does.
pub fn forge_pr(words: &[&str], loud: bool) -> Ran {
    let r = crate::forge_pr::call(words, &crate::forge_pr::Sys::over(map_path()));
    if loud {
        eprint!("{}", r.err);
    }
    r
}

/// forge_pr's `fetch` (the repo's fetch lock, a retry, killed after SECS) over this host's forge credentials: the
/// reap runs headless, with no ssh-agent key. A failure's cause is on its stdout.
pub fn forge_fetch(dir: &str, secs: &str, args: &[&str]) -> Ran {
    let mut sys = crate::forge_pr::Sys::over(map_path());
    sys.env = crate::forge_pr::creds_env(&sys);
    let mut words = vec!["fetch", dir, secs];
    words.extend_from_slice(args);
    crate::forge_pr::call(&words, &sys)
}

/// forge_pr::pr_dir: the checkout a PR's repo has here, nothing for none.
pub fn pr_dir(pr: &str, project: &str) -> String {
    let r = forge_pr(&["dir", pr, project], false);
    r.out.trim_end_matches('\n').to_string()
}

/// forge_pr::ref_forgejo's answer: HOST/OWNER/REPO when it exits 0, else None (GitHub, or a forge it
/// could not read), and what it printed either way.
pub fn ref_forge(pr: &str, dir: &str) -> (Option<String>, String) {
    let r = forge_pr(&["ref-forge", pr, dir], false);
    let out = r.out.trim_end_matches('\n').to_string();
    (r.ok().then(|| out.clone()), out)
}

pub use crate::forge_pr::{is_repo_ref, split_ref};

/// The bash's `[[ $w =~ ^[a-z0-9-]+$ ]]` (a harness) and `^[A-Za-z0-9_-]+$` (a session id).
pub fn harness_word(w: &str) -> bool {
    !w.is_empty()
        && w.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_path_is_the_environment_else_its_default() {
        let s = fleet_base::test_util::calls::Script::new();
        s.env("LANE_CACHE", "/c/lanes")
            .env("ITEM_SKIPS", "")
            .env("FLEET_DISPATCH_STATE", "/st")
            .env("DISPATCH_TRAINEE_REPOS", "")
            .env("DOTFILES", "/pub");
        assert_eq!(lane_cache(), "/c/lanes");
        assert_eq!(item_skips(), "/st/item-skips.tsv");
        assert_eq!(trainee_repos(), "/pub");
        s.env("LANE_CACHE", "")
            .env("ITEM_SKIPS", "/s/skips")
            .env("DISPATCH_TRAINEE_REPOS", "/a /b");
        // NEGATIVE CONTROL: an empty LANE_CACHE is unset, so the default under the dispatch dir.
        assert!(lane_cache().ends_with("/lane-cache"));
        assert_eq!(item_skips(), "/s/skips");
        assert_eq!(trainee_repos(), "/a /b");
    }

    #[test]
    fn words_are_the_harness_and_session_id_shapes() {
        assert!(harness_word("opencode-go") && fleet_store::queue::asks::is_id("ses_A-1"));
        // NEGATIVE CONTROL
        assert!(
            !harness_word("Codex")
                && !harness_word("")
                && !fleet_store::queue::asks::is_id("a b")
                && !fleet_store::queue::asks::is_id("../x")
        );
    }

    #[test]
    fn the_cuts_read_as_their_parameter_expansions() {
        assert_eq!(split_ref("o/r#12"), ("o/r", "12"));
        assert_eq!(split_ref("12"), ("12", "12"));
        assert!(is_repo_ref("o/r#1"));
        assert!(!is_repo_ref("o#1/r"));
        assert!(!is_repo_ref("12"));
    }

    #[test]
    fn a_failed_childs_last_line_is_its_stderrs_when_it_said_one() {
        let r = |out: &str, err: &str| Ran {
            code: 1,
            out: out.into(),
            err: err.into(),
        };
        assert_eq!(last_line(&r("a\nb\n", "")), "b");
        assert_eq!(last_line(&r("a\n", "x\nboard refused\n")), "board refused");
        assert_eq!(last_line(&r("", "")), "");
    }
}
