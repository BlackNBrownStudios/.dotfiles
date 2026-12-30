//! Starting a session on an account: `pick`, `run` and `scope`, and the launch verbs (`link`,
//! `plans-store`, `token`, `token push`, `token-prefix`, `setup-token`, `check tokens`) and the park
//! verbs (`park`, `unpark`, `move`, `cancel-ci`, `trust`, in `park`). Usage is the tool's help
//! (usage.txt): pick ranks the usage rows fetch.rs reads (`accounts-json`).

use super::accounts::Ctx;
use super::{cli, link, park, setup, token};
use crate::{env_set, which};
use agent_core::cmd::unit_part;
use fleet_base::json::{self, Value};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The launch verb `args` names, run here; `None` for any other call (cli.rs's report verbs).
pub fn main(words: &[String]) -> Option<i32> {
    let (verb, rest) = words.split_first()?;
    let first = rest.first().map_or("", String::as_str);
    // The context, or exit 1 having said why: a binary outside its checkout has no lib or bin.
    let with = |f: &dyn Fn(&Ctx, &Path) -> i32| -> i32 {
        let ctx = fleet_base::checkout::own_exe()
            .map_err(|e| format!("cannot resolve its own path: {e}"))
            .and_then(|exe| Ok((Ctx::new(&fleet_base::checkout::local()?), exe)));
        match ctx {
            Ok((c, exe)) => f(&c, &exe),
            Err(e) => {
                eprintln!("claude-acct: {e}");
                1
            }
        }
    };
    Some(match (verb.as_str(), first) {
        ("scope", _) => scope(rest),
        ("pick", _) => with(&|c, _| match pick(c, first) {
            Ok(dir) => {
                println!("{dir}");
                0
            }
            Err(code) => code,
        }),
        ("run", _) => with(&|c, exe| run(c, exe, rest)),
        ("link", _) => with(&|c, _| {
            link::link(c);
            0
        }),
        ("plans-store", _) => with(&|c, _| link::plans_store(c, first == "--init")),
        ("token", "push") => with(&|c, _| token::push(c, &rest[1..])),
        ("token", _) => with(&|c, _| token::token(c, first)),
        ("token-prefix", _) => with(&|c, _| token::token_prefix(c, first)),
        ("setup-token", _) => with(&|c, _| setup::setup_token(c, rest)),
        ("check", "tokens") => with(&|c, _| token::check_tokens(c)),
        ("move" | "park" | "unpark" | "cancel-ci" | "trust", _) => {
            with(&|c, _| park::main(c, verb, rest))
        }
        _ => return None,
    })
}

/// The usage rows of every account (fetch.rs, nospend): what pick ranks. None when the settings
/// or the rows cannot be read, having said why.
pub(crate) fn accounts_json(c: &Ctx) -> Vec<Value> {
    let Ok(env) = cli::Env::load(&c.local) else {
        return Vec::new();
    };
    env.reader().usage(true, false, "").unwrap_or_else(|e| {
        eprintln!("claude-acct: {e}");
        Vec::new()
    })
}

/// The row whose week is cheapest to spend from: the lowest `rank` among the rows read, the first
/// in file order on a tie (so main wins it). A rank that is not a number sorts first, as `sort -g`
/// put one.
pub(crate) fn best(rows: &[Value]) -> Option<&Value> {
    let rank = |r: &Value| {
        r.get("rank")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NEG_INFINITY)
    };
    rows.iter()
        .filter(|r| r.get("state").and_then(Value::as_str) != Some("unread"))
        .fold(None, |b: Option<&Value>, r| match b {
            Some(b) if rank(b) <= rank(r) => Some(b),
            _ => Some(r),
        })
}

/// `5h <p>, 7d <p>`: each window's percent rounded down, `-` when unread.
pub(crate) fn note(r: &Value) -> String {
    let p = |k: &str| match r.get(k) {
        Some(Value::Null) | None => "-".into(),
        Some(v) => v
            .as_f64()
            .map_or_else(|| v.text(), |n| format!("{}%", json::num(n.floor()))),
    };
    format!("5h {}, 7d {}", p("five_hour"), p("week_used"))
}

/// `pick [name]`: the CLAUDE_CONFIG_DIR to use (empty: main), after `link`. Told, never refused: a
/// human start goes ahead whatever the pace, and never moves to the paid Lazer reserve on its own;
/// the hint names it, `cl --lazer` is the human's choice. The one automatic path onto Lazer is a
/// dispatch run pass routing an item there (fleet-dispatch start_item). `Err` is the exit code.
pub fn pick(c: &Ctx, name: &str) -> Result<String, i32> {
    link::link(c);
    if !name.is_empty() {
        return c.dir_of(name).map_err(|e| {
            eprintln!("{e}");
            1
        });
    }
    let (say, dir) = told(&accounts_json(c));
    for l in say {
        eprintln!("{l}");
    }
    Ok(dir)
}

/// What `pick` with no name says on stderr for `rows`, and the dir it prints (empty: main).
pub(crate) fn told(rows: &[Value]) -> (Vec<String>, String) {
    let Some(b) = best(rows) else {
        return (
            vec!["claude-acct: no usage data, using the default account".into()],
            String::new(),
        );
    };
    let name = b.get("name").map(Value::text).unwrap_or_default();
    let mut say = vec![format!("claude-acct: {name} ({})", note(b))];
    let room = b.get("room");
    if room.and_then(|r| r.get("ok")) == Some(&Value::Bool(false)) {
        let why = room
            .and_then(|r| r.get("why"))
            .map(Value::text)
            .unwrap_or_else(|| "null".into());
        say.push(format!(
            "claude-acct: {name} would be refused an automatic start, {why}; this start goes ahead"
        ));
    }
    if rows.iter().all(|r| r.at("room").at("capped").truthy()) {
        say.push(
            "claude-acct: every account is spent; cl --lazer runs Sonnet on the Lazer reserve, where dispatch passes already route Sonnet-lane items"
                .into(),
        );
    }
    (say, b.get("dir").map(Value::text).unwrap_or_default())
}

/// `~/.config/shared-hooks/claude-telemetry.sh`, the one home of a Claude start's export environment and
/// of the guard that keeps it on the LAN, run as a program (its header names the verbs).
pub fn telemetry(home: &Path) -> PathBuf {
    home.join(".config/shared-hooks/claude-telemetry.sh")
}

/// The environment claude-telemetry.sh's `verb` gives a command, read from an `env -0` run under it.
/// Empty where the file is not deployed; empty too, said on stderr, where it is broken or older than its
/// verbs (it then runs nothing and may still exit 0), so no start ever waits on telemetry working.
pub fn telemetry_env(home: &Path, verb: &str) -> Vec<(OsString, OsString)> {
    let f = telemetry(home);
    if !f.is_file() {
        return Vec::new();
    }
    let mut cmd = Command::new("bash");
    cmd.arg(&f).args([verb, "env", "-0"]);
    cmd.stdin(Stdio::null()).stderr(Stdio::inherit());
    let out = fleet_base::output(&mut cmd)
        .ok()
        .filter(|o| o.status.success());
    let out = out.map_or_else(Vec::new, |o| o.stdout);
    let vars: Vec<_> = out.split(|b| *b == 0).filter_map(env_pair).collect();
    if vars.is_empty() {
        let f = f.display();
        eprintln!("{f} {verb} ran nothing, so this start has no telemetry");
    }
    vars
}

/// One `NAME=value` of an `env -0`.
fn env_pair(line: &[u8]) -> Option<(OsString, OsString)> {
    let at = line.iter().position(|b| *b == b'=').filter(|at| *at > 0)?;
    let word = |b: &[u8]| OsStr::from_bytes(b).to_os_string();
    Some((word(&line[..at]), word(&line[at + 1..])))
}

/// `run [--acct <name>] [claude args]`: exec claude on the account pick chooses. Main is the unset
/// dir, so an alt account inherited from a parent session is dropped, not passed on. Unattended
/// runs pick through agentctl-run instead; runner_contract.bats fails on a claude started any other
/// way.
fn run(c: &Ctx, exe: &Path, args: &[String]) -> i32 {
    let (dir, args) = if args.first().is_some_and(|a| a == "--acct") {
        let Some(name) = args.get(1).filter(|n| !n.is_empty()) else {
            eprintln!("claude-acct run: --acct needs an account name");
            return 1;
        };
        match pick(c, name) {
            Ok(d) => (d, &args[2..]),
            Err(_) => return 1,
        }
    } else {
        (pick(c, "").unwrap_or_default(), args)
    };
    let mut cmd = Command::new(exe);
    cmd.envs(telemetry_env(&agent_core::session::home(), "launch"));
    if dir.is_empty() {
        cmd.env_remove("CLAUDE_CONFIG_DIR");
    } else {
        cmd.env("CLAUDE_CONFIG_DIR", &dir);
    }
    // The account's own token, or none: one inherited from a parent session is another account's.
    cmd.env_remove("CLAUDE_CODE_OAUTH_TOKEN");
    let word = if dir.is_empty() { "-" } else { &dir };
    if let Some(t) = token::token_of(c, word).filter(|t| !t.is_empty()) {
        cmd.env("CLAUDE_CODE_OAUTH_TOKEN", t);
    }
    // An account session's harness is claude, which the Stop hook records when none is set: a
    // gateway parent's AGENT_HARNESS (claude-lazer) must not label it.
    cmd.env_remove("AGENT_HARNESS");
    cmd.args(["scope", "claude"]);
    if is_hand_start(args) {
        cmd.arg("--settings").arg(hand_settings(&c.local));
    }
    cmd.args(args);
    exec_or_die("run", &mut cmd)
}

/// The settings a session the human opens runs on, over the shared ones: its wider compaction window.
/// A flag, not an env var, so nothing the session starts inherits it. `local` is `<checkout>/.local`.
pub(crate) fn hand_settings(local: &Path) -> PathBuf {
    local.with_file_name(".config/claude/hand-settings.json")
}

/// Whether `run`'s arguments open a session for the human: not a headless `-p` child, nor a caller
/// that brings its own `--settings`, which Claude would read instead of this one.
fn is_hand_start(args: &[String]) -> bool {
    !args.iter().any(|a| {
        matches!(a.as_str(), "-p" | "--print" | "--settings") || a.starts_with("--settings=")
    })
}

/// exec `cmd`; on failure the shell's codes, 127 for a command not found and 126 for any other.
fn exec_or_die(verb: &str, cmd: &mut Command) -> i32 {
    let err = cmd.exec();
    eprintln!(
        "claude-acct {verb}: {}: {err}",
        cmd.get_program().to_string_lossy()
    );
    if err.kind() == std::io::ErrorKind::NotFound {
        127
    } else {
        126
    }
}

/// A process's parent pid, from `/proc/<pid>/status`.
fn ppid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find_map(|l| l.strip_prefix("PPid:"))
        .and_then(|v| v.trim().parse().ok())
}

/// The tmux server's pid, the second field of `TMUX` (`<socket>,<server pid>,<session>`).
fn tmux_server(tmux: &str) -> Option<String> {
    tmux.split(',').nth(1).map(str::to_string)
}

/// The project the working dir belongs to: project-map's `project_for_path`, the Rust twin of the
/// shared hooks' `resolve_project_name`.
fn project_name() -> String {
    project_map::project_for_path(&logical_cwd().to_string_lossy())
}

/// The working dir as bash's `$PWD` spells it: the inherited `PWD` when it is absolute and names
/// this dir (a path through a symlink stays as typed), else the physical one.
pub(crate) fn logical_cwd() -> std::ffi::OsString {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &std::path::Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    std::env::var_os("PWD")
        .filter(|p| p.as_encoded_bytes().first() == Some(&b'/'))
        .filter(|p| id(p.as_ref()).is_some_and(|i| id(".".as_ref()) == Some(i)))
        .or_else(|| std::env::current_dir().ok().map(|p| p.into_os_string()))
        .unwrap_or_default()
}

/// The user manager's private socket, which `busctl --user` talks to.
fn user_manager() -> bool {
    use std::os::unix::fs::FileTypeExt;
    let rt = env_set("XDG_RUNTIME_DIR").unwrap_or_else(|| "/nonexistent".into());
    which("busctl").is_some()
        && std::fs::metadata(format!("{rt}/systemd/private"))
            .is_ok_and(|m| m.file_type().is_socket())
}

/// `scope <command...>`: move this process into its own systemd user scope, named
/// `agent-<project>-<item>-<pid>.scope` (the item empty for a hand start), then exec the command,
/// so its pid (a dispatch pane's pid) stays the same. node-inventory-metrics (home-config) reports
/// each scope's CPU and memory with its project and queue item, and agent-host-budget's agent-.scope
/// drop-in holds it to the agent CPUs. In a tmux pane the description reads as tmux's own, "tmux
/// child pane <pid> ... launched by process <server pid>", so `wt orphans` ends what the session
/// left once the pane closes (worktree.sh wt_closed_pane_scopes reads both pids by word position:
/// keep the shape). A hand start outside tmux is the human's own terminal session: it stays in that
/// terminal's scope, which agent-hold never lowers and the agent CPU cap never holds. With no user
/// manager, or when the manager refuses the scope, the command runs unscoped, and says so. Either
/// way an agent session writes no core files (`no_core_files`); the human's terminal keeps its limit.
fn scope(args: &[String]) -> i32 {
    let Some((prog, rest)) = args.split_first() else {
        eprintln!("claude-acct scope: name a command");
        return 2;
    };
    let mut cmd = Command::new(prog);
    cmd.args(rest);
    if !cfg!(target_os = "linux") {
        return exec_or_die("scope", &mut cmd);
    }
    let pid = std::process::id();
    let item = env_set("AGENT_QUEUE_ITEM").unwrap_or_default();
    let spid = env_set("TMUX")
        .and_then(|t| tmux_server(&t))
        .unwrap_or_default();
    let pane = pane_of(pid, &spid);
    if item.is_empty() && pane.is_none() {
        return exec_or_die("scope", &mut cmd);
    }
    no_core_files();
    if !user_manager() {
        eprintln!(
            "claude-acct scope: no systemd user manager here, so this session runs in no agent scope"
        );
        return exec_or_die("scope", &mut cmd);
    }
    let p = project_name();
    let unit = format!("agent-{}-{}-{pid}.scope", unit_part(&p), unit_part(&item));
    if !start_scope(&unit, pid, &description(&p, &item, pane, &spid)) {
        eprintln!(
            "claude-acct scope: the user manager did not start {unit}, so this session runs in no agent scope"
        );
    }
    exec_or_die("scope", &mut cmd)
}

/// The `struct rlimit` of Linux, whose `rlim_t` is a u64 on every target the fleet runs.
#[repr(C)]
struct Rlimit {
    cur: u64,
    max: u64,
}

const RLIMIT_CORE: i32 = 4; // mechanism: the kernel resource number, 4 on every Linux arch the fleet runs

extern "C" {
    fn getrlimit(resource: i32, rlim: *mut Rlimit) -> i32;
    fn setrlimit(resource: i32, rlim: *const Rlimit) -> i32;
}

/// Set this process's soft core limit to 0, so nothing an agent session runs writes a core file.
/// Its crash repros (ar-9931's 13 bash aborts on hp-victus, ar-9978) paged NodeCoreDumpStorm,
/// which counts core files. systemd-coredump still logs each crash, and the hard limit stays, so a
/// session that needs a core raises it with `ulimit -c unlimited`.
fn no_core_files() {
    let mut r = Rlimit { cur: 0, max: 0 };
    // SAFETY: both calls only read or write the one struct passed, which outlives them.
    unsafe {
        if getrlimit(RLIMIT_CORE, &mut r) == 0 {
            r.cur = 0;
            setrlimit(RLIMIT_CORE, &r);
        }
    }
}

/// The pane's pid, the ancestor of `pid` the tmux server `spid` started; `None` outside a pane.
fn pane_of(pid: u32, spid: &str) -> Option<u32> {
    if spid.is_empty() {
        return None;
    }
    let mut pane = pid;
    while let Some(pp) = ppid(pane) {
        if pp.to_string() == spid {
            return Some(pane);
        }
        if pp <= 1 {
            return None;
        }
        pane = pp;
    }
    None
}

/// The scope's description; in a pane, tmux's own shape (`wt orphans` reads it by word position).
fn description(p: &str, item: &str, pane: Option<u32>, spid: &str) -> String {
    let mut d = format!(
        "agent session for {}",
        if p.is_empty() { "no project" } else { p }
    );
    if !item.is_empty() {
        d.push_str(&format!(" item {item}"));
    }
    match pane {
        Some(pane) => format!("tmux child pane {pane} runs {d} launched by process {spid}"),
        None => d,
    }
}

/// Ask the user manager for the scope holding `pid`. systemd-run --scope would exec the command
/// itself, and a scope it fails to start (a name a leftover scope still holds, a manager that
/// refuses it) would then start no session at all.
fn start_scope(unit: &str, pid: u32, d: &str) -> bool {
    fleet_base::status(
        Command::new("busctl")
            .args(scope_args(unit, pid, d))
            .stdout(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// The busctl call for `start_scope`. OOMPolicy=continue: a kernel OOM kill of one child (a rustc)
/// fails only that command, where the default `stop` fails the scope and ends the session with it.
fn scope_args(unit: &str, pid: u32, d: &str) -> Vec<String> {
    [
        "--user",
        "call",
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
        "StartTransientUnit",
        "ssa(sv)a(sa(sv))",
        unit,
        "fail",
        "4",
        "PIDs",
        "au",
        "1",
        &pid.to_string(),
        "Description",
        "s",
        d,
        "CollectMode",
        "s",
        "inactive-or-failed",
        "OOMPolicy",
        "s",
        "continue",
        "0",
    ]
    .map(String::from)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| json::parse(l).unwrap()).collect()
    }

    #[test]
    fn a_telemetry_file_that_runs_nothing_gives_no_environment_and_a_good_one_its_own() {
        let s = fleet_base::test_util::Scratch::new("telemetry-env");
        let f = telemetry(&s.0);
        assert!(telemetry_env(&s.0, "launch").is_empty(), "not deployed");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        // One older than its verbs only sets variables and exits 0; one with a syntax error exits 2.
        for bad in ["export A=1\n", "if then\n"] {
            std::fs::write(&f, bad).unwrap();
            assert!(telemetry_env(&s.0, "launch").is_empty(), "{bad}");
        }
        std::fs::write(&f, "export T9=\"$1 a=b\"; exec \"${@:2}\"\n").unwrap();
        let got = telemetry_env(&s.0, "launch");
        assert!(got.contains(&("T9".into(), "launch a=b".into())), "{got:?}");
    }

    #[test]
    fn a_hand_start_gets_a_wider_window_and_a_headless_or_configured_one_nothing() {
        let words = |a: &str| a.split(' ').map(String::from).collect::<Vec<_>>();
        for hand in ["", "-r sid-1", "--permission-mode plan -c"] {
            assert!(is_hand_start(&words(hand)), "{hand}");
        }
        for not in ["-p hi", "--print hi", "--settings /x", "--settings=/x"] {
            assert!(!is_hand_start(&words(not)), "{not}");
        }
        // The file it names sets a wider window than the shared settings a dispatched session runs on.
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."));
        let window = |f: &Path| {
            let v = json::parse(&std::fs::read_to_string(f).unwrap()).unwrap();
            v.get("autoCompactWindow").and_then(Value::as_f64).unwrap()
        };
        let hand = window(&hand_settings(&root.join(".local")));
        assert!(hand > window(&root.join(".claude/settings.json")), "{hand}");
    }

    #[test]
    fn best_is_the_lowest_rank_read_and_the_first_on_a_tie() {
        let r = rows(&[
            r#"{"name":"main","rank":2,"state":"ok"}"#,
            r#"{"name":"alt","rank":1,"state":"ok"}"#,
            r#"{"name":"b","rank":1,"state":"ok"}"#,
            r#"{"name":"gone","rank":0,"state":"unread"}"#,
        ]);
        assert_eq!(
            best(&r)
                .and_then(|b| b.get("name"))
                .map(Value::text)
                .as_deref(),
            Some("alt")
        );
        let r = rows(&[
            r#"{"name":"main","rank":1}"#,
            r#"{"name":"alt","rank":null}"#,
        ]);
        assert_eq!(
            best(&r)
                .and_then(|b| b.get("name"))
                .map(Value::text)
                .as_deref(),
            Some("alt"),
            "a rank that is not a number sorts first"
        );
        assert!(best(&rows(&[r#"{"name":"m","rank":1,"state":"unread"}"#])).is_none());
    }

    #[test]
    fn told_names_the_pick_warns_past_its_pace_and_hints_lazer_only_when_every_account_is_spent() {
        let (say, dir) = told(&[]);
        assert_eq!(
            say,
            ["claude-acct: no usage data, using the default account"]
        );
        assert_eq!(dir, "", "no rows: the default account");
        let r = rows(&[
            r#"{"name":"main","dir":"","rank":1,"state":"ok","five_hour":100,"week_used":40,"room":{"ok":false,"why":"15 points over its weekly pace","capped":true}}"#,
            r#"{"name":"alt","dir":"/a","rank":2,"state":"ok","five_hour":20,"week_used":99,"room":{"ok":true,"capped":false}}"#,
        ]);
        let (say, dir) = told(&r);
        assert_eq!(dir, "", "refused, and still picked");
        assert_eq!(
            say,
            [
                "claude-acct: main (5h 100%, 7d 40%)",
                "claude-acct: main would be refused an automatic start, 15 points over its weekly pace; this start goes ahead",
            ],
            "an account with room left: no Lazer hint"
        );
        let r = rows(&[
            r#"{"name":"main","dir":"","rank":2,"state":"ok","five_hour":100,"week_used":40,"room":{"capped":true}}"#,
            r#"{"name":"alt","dir":"/a","rank":1,"state":"ok","five_hour":20,"week_used":100,"room":{"capped":true}}"#,
        ]);
        let (say, dir) = told(&r);
        assert_eq!(dir, "/a", "the pick stays on the subscription");
        assert_eq!(say.len(), 2, "{say:?}");
        assert!(
            say[1].contains("cl --lazer runs Sonnet on the Lazer reserve"),
            "{say:?}"
        );
    }

    #[test]
    fn note_floors_each_window_and_dashes_an_unread_one() {
        let r = json::parse(r#"{"five_hour":12.9,"week_used":null}"#).unwrap();
        assert_eq!(note(&r), "5h 12%, 7d -");
        let r = json::parse(r#"{"five_hour":0,"week_used":99.99}"#).unwrap();
        assert_eq!(note(&r), "5h 0%, 7d 99%");
    }

    #[test]
    fn the_tmux_server_is_the_second_field() {
        assert_eq!(
            tmux_server("/tmp/tmux-1000/default,4242,3").as_deref(),
            Some("4242")
        );
        assert_eq!(tmux_server("nocomma"), None);
    }

    #[test]
    fn ppid_reads_this_process_parent() {
        let me = std::process::id();
        let parent = std::os::unix::process::parent_id();
        if cfg!(target_os = "linux") {
            assert_eq!(ppid(me), Some(parent));
        }
    }

    #[test]
    fn report_verbs_are_not_taken_here() {
        for args in [&["status"][..], &["check", "usage"], &[]] {
            let words: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            assert_eq!(main(&words), None, "{args:?}");
        }
    }

    #[test]
    fn best_reads_a_rank_written_with_a_fraction_as_a_number() {
        let r = rows(&[
            r#"{"name":"main","rank":2.0}"#,
            r#"{"name":"alt","rank":1.0}"#,
        ]);
        assert_eq!(
            best(&r)
                .and_then(|b| b.get("name"))
                .map(Value::text)
                .as_deref(),
            Some("alt")
        );
    }

    #[test]
    fn note_floors_a_literal_written_with_a_fraction() {
        let r = json::parse(r#"{"five_hour":null,"week_used":32.0}"#).unwrap();
        assert_eq!(note(&r), "5h -, 7d 32%");
    }

    #[test]
    fn the_scope_keeps_running_past_a_kernel_oom_kill_of_one_child() {
        let a = scope_args("agent-x-y-1.scope", 42, "d");
        let props = a.iter().position(|s| s == "fail").unwrap() + 1;
        assert_eq!(a[props], "4", "the property count matches the list");
        let oom = a.iter().position(|s| s == "OOMPolicy").unwrap();
        assert_eq!(a[oom + 1..oom + 3], ["s", "continue"]);
        assert_eq!(a.last().map(String::as_str), Some("0"), "no aux units");
    }
}
