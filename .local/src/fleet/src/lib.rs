//! The fleet tools in Rust. Each tool keeps its old name as a `[[bin]]`.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]
#![cfg_attr(
    test,
    allow(
        dead_code_pub_in_binary,
        reason = "a library's test build is an executable, where a pub item no test calls would be reported"
    )
)]

pub mod acct;
pub mod agent_agy;
pub mod agent_codex;
pub mod agent_web;
pub mod agent_web_record;
pub mod agentctl;
pub mod ancestry;
pub mod ask;
pub mod ask_local;
pub mod assess;
pub mod base64;
pub mod bench;
pub mod bench_store;
pub mod board_keys;
pub mod budget;
pub mod build;
pub mod calls;
pub mod checkout_work;
pub mod checks;
pub mod child;
pub mod claude_end;
pub mod claude_status;
pub mod close_diff;
pub mod cloud_run;
pub mod columns;
pub mod control_menu;
pub mod coord_watch;
pub mod core_cli;
pub mod day_log;
pub mod defaults;
pub mod deploy;
pub mod deploy_step;
pub mod dirty;
pub mod dispatch;
pub mod dispatch_conf;
pub mod dispatch_constants;
pub mod docs_cleanup;
pub mod failed_units;
pub mod figure;
pub mod fleet_agent;
pub mod fleet_view;
pub mod forge;
pub mod forge_pr;
pub mod fs_path;
pub mod gh_app;
mod gh_budget;
pub mod gh_run_wait;
pub mod gh_wrap;
pub mod git_creds;
pub mod hold;
pub mod holder_file;
mod host_marks;
pub mod host_ssh;
pub mod hosts;
pub mod item_prs;
pub mod judge;
pub mod judge_eval;
pub mod kept;
pub mod kinds;
pub mod kubeconfig;
pub(crate) mod lab_feed;
pub mod land;
pub mod lane_runs;
pub mod layout_check;
pub mod lease;
pub mod lessons;
pub mod links_rules;
pub mod live_sessions;
pub mod lost_closes;
pub mod lost_runner;
pub mod machine;
pub mod machine_mode_cli;
pub(crate) mod md_splice;
pub mod mem0;
pub mod moved;
pub mod mqtt;
pub mod node;
pub mod opencode_db;
pub mod outcome_rows;
pub mod outcomes;
pub mod pane_guard;
pub mod panel;
pub mod phone;
pub mod planlinks;
pub mod planphase;
pub mod planrules;
pub mod plans;
pub mod pmap;
pub mod pr_ci;
pub mod pr_viewer;
pub mod presence;
pub mod procs;
pub mod project;
pub mod projects_finder;
pub mod prompt;
pub mod proof;
pub mod propose;
pub mod quarantine_expiry;
pub mod questions;
pub mod queue;
pub mod queue_item;
pub mod rbw_put;
pub mod red_fix;
pub mod release_cut;
pub mod release_state;
pub mod request;
pub mod requeue;
pub mod research;
pub mod retired;
pub mod rgs;
pub mod rotated;
pub mod row_tags;
pub mod run;
pub mod runners_hold;
pub mod runtypes;
pub mod said;
pub mod sandbox;
pub mod schedules;
pub mod session_outcomes;
pub mod session_registry;
pub mod session_snapshot;
pub mod sessions;
pub mod settings_cli;
pub mod shepherd;
pub mod skill_drift;
pub mod sms;
pub mod stage_check;
pub mod stage_hold;
pub mod state_doc;
pub mod steps;
pub mod stop_hook;
pub mod stop_reason;
pub mod stopped_line;
pub mod store;
pub mod store_fsck;
pub mod store_remote;
pub mod store_sync;
pub mod streaks;
pub mod stream;
pub mod switches;
pub mod telemetry;
pub mod termux_lease;
pub mod text;
pub mod timeline;
pub mod tmx;
pub mod triage;
pub mod triage_files;
pub mod usage;
pub mod version_notes;
pub mod voice;
pub mod wake_signal;
pub mod wave_roll;
pub mod web_check;
pub mod wind_down;
pub mod worker_rows;
pub mod wt;

/// How long a job's GitHub reads may wait out a rate limit (`GH_APP_WAIT_UNTIL`, .local/bin/gh): a spent budget
/// resets within the hour, so one hour covers any back-off. day-log's nightly reads and every deploy-step step use it.
pub const GH_WAIT_S: i64 = 3600; // mechanism: GitHub's budget window

/// The bash `die` of a front: TOOL's message on stderr, then the exit code the caller returns (2 is a usage or
/// config error).
pub(crate) fn die(tool: &str, code: i32, msg: &str) -> i32 {
    eprintln!("{tool}: {msg}");
    code
}

/// The checkout of the repo that owns a project, in the project map (`agent-core project repo-path`): the
/// project's tracker repo, else its own name, then the first path listed for it.
pub(crate) fn repo_path(map: &fleet_base::json::Value, project: &str) -> String {
    let tracked = map.at("trackers").at(project).at("repo");
    let name = if tracked.truthy() {
        fleet_base::json::shell_text(tracked)
    } else {
        project.to_string()
    };
    let paths = map.at("paths").entries();
    let listed = paths
        .iter()
        .find(|(_, v)| v.as_str() == Some(name.as_str()));
    listed.map(|(k, _)| k.clone()).unwrap_or_default()
}

/// The project registry, None when it cannot be read.
pub(crate) fn registry() -> Option<project_map::Registry> {
    project_map::Registry::from_path(&map_path())
}

/// The project map's path, its variables read through [`fleet_base::var`], so a test's scripted variables reach it.
pub(crate) fn map_path() -> std::path::PathBuf {
    project_map::map_path_by(fleet_base::var)
}

/// A file as text, invalid UTF-8 replaced; None when it cannot be read.
pub(crate) fn read_text(p: impl AsRef<std::path::Path>) -> Option<String> {
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// When `p` last changed, None when it cannot be read.
pub fn mtime(p: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Delete the files directly under `dir` whose name `keep` passes and that are older than `age`.
pub(crate) fn prune(dir: &std::path::Path, keep: impl Fn(&str) -> bool, age: std::time::Duration) {
    let Some(cut) = std::time::SystemTime::now().checked_sub(age) else {
        return;
    };
    for f in agent_core::paths::files_named(dir, keep) {
        if mtime(&f).is_some_and(|t| t < cut) {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// A day, the unit every [`prune`] counts in.
pub(crate) const DAY: std::time::Duration = std::time::Duration::from_secs(86_400);

/// All of stdin as text for a verb that takes no [`Call`]: an unreadable stdin reads as empty, as `$(cat)`
/// over a closed one did, and a byte that is not UTF-8 reads as a replacement character, which no word
/// match takes for a letter.
pub(crate) fn stdin() -> String {
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut b);
    String::from_utf8_lossy(&b).into_owned()
}

/// An exit status as bash reads it: the code, or 128 + the signal that killed it.
pub(crate) fn rc_of(s: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
}

/// The exit a command that could not start takes, as bash's: 127 not found, else 126.
pub(crate) fn exec_rc(e: &std::io::Error) -> i32 {
    if e.kind() == std::io::ErrorKind::NotFound {
        127
    } else {
        126
    }
}

/// `$(cmd 2>&1 </dev/null)`: the exit as bash reads it (127 or 126 for one that would not start,
/// with the error as its text) and both streams in the order written, trailing newlines cut.
/// The one reader of a command's merged output: wave_roll, autopull and user_units_failed call it.
pub(crate) fn joined(c: &mut std::process::Command) -> (i32, String) {
    use std::process::Stdio;
    let Ok((mut r, w)) = std::io::pipe() else {
        return (126, String::new());
    };
    let Ok(w2) = w.try_clone() else {
        return (126, String::new());
    };
    c.stdin(Stdio::null()).stdout(w).stderr(w2);
    let child = fleet_base::spawn(c);
    // The parent's copies of the write end go, or the read never ends.
    c.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = match child {
        Ok(ch) => ch,
        Err(e) => {
            return (
                exec_rc(&e),
                format!("{}: {e}", c.get_program().to_string_lossy()),
            )
        }
    };
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut r, &mut b);
    let rc = child.wait().map(rc_of).unwrap_or(1);
    (
        rc,
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// `${K:-default}`.
pub(crate) fn var_or(k: &str, default: &str) -> String {
    env_set(k).unwrap_or_else(|| default.into())
}

/// The default a `(NAME, default)` settings table gives `name`, None for a name it does not list.
pub(crate) fn table_default(table: &[(&str, &'static str)], name: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

/// A variable as bash's `${NAME:-}` reads it: empty is unset.
pub(crate) fn env_set(name: &str) -> Option<String> {
    Some(fleet_base::var(name)).filter(|v| !v.is_empty())
}

/// A whole number from the environment, `default` when unset or not a number.
pub(crate) fn env_i64(name: &str, default: i64) -> i64 {
    env_set(name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// One line to stdout. A closed pipe or pane (EPIPE: Rust ignores SIGPIPE, so println! would panic)
/// drops it, so the caller still finishes its work.
pub(crate) fn out_line(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// Print each line, stopping quietly when the reader has gone.
pub(crate) fn print_lines<I: IntoIterator<Item = String>>(lines: I) -> i32 {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for l in lines {
        if writeln!(out, "{l}").is_err() {
            return 0;
        }
    }
    let _ = out.flush();
    0
}

/// `s` as a count when it is all ASCII digits, none when empty or anything else.
pub(crate) fn count(s: &str) -> Option<i64> {
    agent_core::digits(s).then(|| s.parse().ok()).flatten()
}

/// Sentinel's fix watermark (`SENTINEL_SINCE`) when it is an epoch, else 0: no watermark, so everything counts.
pub(crate) fn fix_since() -> i64 {
    count(&fleet_base::var("SENTINEL_SINCE")).unwrap_or(0)
}

/// Item `i` of a row or an argv, empty past its last, as a bash function reads `$i`.
pub(crate) fn nth(row: &[String], i: usize) -> &str {
    row.get(i).map_or("", String::as_str)
}

/// The first executable `name` on PATH, as `command -v` finds it.
pub(crate) fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| agent_core::paths::executable(p))
}

unsafe extern "C" {
    fn getuid() -> u32;
}

/// This process's real user id.
pub(crate) fn uid() -> u32 {
    // SAFETY: getuid takes nothing and cannot fail.
    unsafe { getuid() }
}

/// A shell word in single quotes, one word to bash and zsh.
pub(crate) fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// One word of [A-Za-z0-9._-], safe to use as a file name or an unquoted shell word.
pub(crate) fn word(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The user's runtime dir, as the bash libs name it: `$XDG_RUNTIME_DIR`, else `/run/user/<uid>` (cron and
/// ssh set none), so a writer and its reader always meet, never in a shared /tmp.
pub(crate) fn runtime_dir() -> std::path::PathBuf {
    env_set("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(format!("/run/user/{}", agent_core::procmap::euid()))
        })
}

/// The stdout a verb prints, written whole: a closed pipe is no error.
pub(crate) fn out(text: &str) {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    let _ = o.flush();
}
/// A tool's `main` and its `--version` line, with the `front` feature only (Cargo.toml), and the verb type
/// for every build.
pub mod front {
    /// Whether this build has the `front` feature: hub-core's build asserts it off.
    pub const FRONT: bool = cfg!(feature = "front");

    /// FNV-1a of this crate's and fleet-base's sources at build time.
    #[cfg(feature = "front")]
    pub const SRC_HASH: &str = env!("FLEET_SRC_HASH");

    /// `<tool> <version> src <hash> bash none`: what `--version` prints, one line, so a node's build can be
    /// read and compared without running a verb. `bash none`, that it checks no bash, is what
    /// crate-links.sh and `deploy::stow` read.
    #[cfg(feature = "front")]
    pub fn version_line(tool: &str) -> String {
        format!(
            "{tool} {} src {SRC_HASH} bash none",
            env!("CARGO_PKG_VERSION")
        )
    }

    /// A tool's `main`: `--version` prints the version line, and every other call is `run`'s, with the
    /// arguments as text, any bytes that are not UTF-8 replaced.
    #[cfg(feature = "front")]
    pub fn main_native(tool: &str, run: fn(&[String]) -> i32) -> ! {
        let args: Vec<String> = std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if args.len() == 1 && args[0] == "--version" {
            println!("{}", version_line(tool));
            std::process::exit(0);
        }
        std::process::exit(run(&args))
    }

    /// A verb: its arguments after the verb's name, and its exit code.
    pub type Verb = fn(&[String]) -> i32;
}

#[cfg(test)]
mod tests {
    use super::front;
    use std::path::Path;

    #[test]
    fn version_line_names_the_tool_and_its_source() {
        let v = front::version_line("fleet-bench");
        assert!(v.starts_with("fleet-bench "), "{v}");
        assert!(
            v.ends_with(&format!(" src {} bash none", front::SRC_HASH)),
            "{v}"
        );
        assert_eq!(front::SRC_HASH.len(), 16);
    }

    #[test]
    fn this_crate_names_no_json_model_but_fleet_bases() {
        fleet_base::json::assert_only_model(Path::new(env!("CARGO_MANIFEST_DIR")), 20);
    }

    /// ar-10684: fleet's release profile stays incremental, or a fleet edit rebuilds the whole lib past
    /// autopull's budget on a 1-job host (the workspace Cargo.toml says why).
    #[test]
    fn release_profile_is_incremental_without_lto() {
        let manifest = include_str!("../../Cargo.toml");
        for (table, line) in [
            ("profile.release.package.fleet", "incremental = true"),
            // Thin LTO, cargo's default, breaks an incremental library's link: Cargo.toml says how.
            ("profile.release", "lto = \"off\""),
        ] {
            let body = manifest
                .split(&format!("\n[{table}]\n"))
                .nth(1)
                .unwrap_or_else(|| panic!("the workspace Cargo.toml has a [{table}] table"));
            let body = body.split("\n[").next().unwrap_or_default();
            assert!(
                body.lines().any(|l| l.trim() == line),
                "[{table}] must set {line}"
            );
        }
    }

    /// Every bin whose source calls `fleet::front` sets `required-features = ["front"]`, or a build
    /// with no default features (hub-core's) fails on the missing `main`s (#7160's review).
    #[test]
    fn every_front_bin_requires_the_front_feature() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest = include_str!("../Cargo.toml");
        for bin in manifest.split("\n[[bin]]\n").skip(1) {
            let bin = bin.split("\n[").next().unwrap_or_default();
            let field = |k: &str| {
                bin.lines()
                    .find_map(|l| l.strip_prefix(k)?.trim().strip_prefix('=').map(str::trim))
                    .map(|v| v.trim_matches('"').to_string())
            };
            let (Some(name), Some(path)) = (field("name"), field("path")) else {
                continue;
            };
            let src = std::fs::read_to_string(dir.join(&path)).unwrap();
            if src.contains("fleet::front::") {
                assert_eq!(
                    field("required-features").as_deref(),
                    Some("[\"front\"]"),
                    "[[bin]] {name} calls fleet::front, so it needs required-features = [\"front\"]"
                );
            }
        }
    }

    #[test]
    fn prune_deletes_only_the_old_files_it_is_told_to() {
        use super::{prune, DAY};
        use fleet_base::test_util::{write, Scratch};
        use std::fs::File;
        use std::time::SystemTime;
        let s = Scratch::new("prune");
        let old = SystemTime::now() - DAY * 2;
        for n in ["a.request", "b.request", "c.keep"] {
            write(&s.0.join(n), "x");
        }
        for n in ["a.request", "c.keep"] {
            File::options()
                .write(true)
                .open(s.0.join(n))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        prune(&s.0, |n| n.ends_with(".request"), DAY);
        assert!(!s.0.join("a.request").exists());
        assert!(s.0.join("b.request").exists(), "a fresh one stays");
        assert!(s.0.join("c.keep").exists(), "one keep does not pass stays");
    }
}
