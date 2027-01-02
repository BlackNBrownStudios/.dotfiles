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
pub mod budget;
pub mod build;
pub mod calls;
pub mod checkout_work;
pub mod checks;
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
pub mod dispatch_constants;
pub mod docs_cleanup;
pub mod figure;
pub mod fleet_agent;
pub mod fleet_view;
pub mod forge;
pub mod forge_pr;
pub mod gh_app;
mod gh_budget;
pub mod gh_run_wait;
pub mod gh_wrap;
pub mod git_creds;
pub mod hold;
pub mod holder_file;
pub mod host_ssh;
pub mod judge;
pub mod judge_eval;
pub mod kinds;
pub mod kubeconfig;
pub(crate) mod lab_feed;
pub mod land;
pub mod layout_check;
pub mod lease;
pub mod lessons;
pub mod live_sessions;
pub mod lost_closes;
pub mod lost_runner;
pub mod machine_mode_cli;
pub(crate) mod md_splice;
pub mod mem0;
pub mod moved;
pub mod mqtt;
pub mod node;
pub mod outcome_rows;
pub mod outcomes;
pub mod pane_guard;
pub mod panel;
pub mod phone;
pub mod pmap;
pub mod pr_ci;
pub mod pr_viewer;
pub mod presence;
pub mod procs;
pub mod projects_finder;
pub mod prompt;
pub mod propose;
pub mod quarantine_expiry;
pub mod questions;
pub mod rbw_put;
pub mod release_cut;
pub mod release_state;
pub mod request;
pub mod research;
pub mod retired;
pub mod rgs;
pub mod rotated;
pub mod run;
pub mod runtypes;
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
pub mod steps;
pub mod stop_hook;
pub mod stop_reason;
pub mod stopped_line;
pub mod store_fsck;
pub mod store_remote;
pub mod store_sync;
pub mod streaks;
pub mod switches;
pub mod termux_lease;
pub mod timeline;
pub mod tmx;
pub mod triage;
pub mod triage_files;
pub mod usage;
pub mod version_notes;
pub mod voice;
pub mod wave_roll;
pub mod web_check;
pub mod wind_down;
pub mod worker_rows;
pub mod wt;

/// How long a job's GitHub reads may wait out a rate limit (`GH_APP_WAIT_UNTIL`, .local/bin/gh): a spent budget
/// resets within the hour, so one hour covers any back-off. day-log's nightly reads and every deploy-step step use it.
pub const GH_WAIT_S: i64 = 3600; // mechanism: GitHub's budget window

/// The project registry, None when it cannot be read.
pub(crate) fn registry() -> Option<project_map::Registry> {
    project_map::Registry::from_path(&fleet_store::map_path())
}

/// A file as text, invalid UTF-8 replaced; None when it cannot be read.
pub(crate) fn read_text(p: impl AsRef<std::path::Path>) -> Option<String> {
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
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
                fleet_base::exec_rc(&e),
                format!("{}: {e}", c.get_program().to_string_lossy()),
            )
        }
    };
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut r, &mut b);
    let rc = child.wait().map(fleet_base::rc_of).unwrap_or(1);
    (
        rc,
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// A whole number from the environment, `default` when unset or not a number.
pub(crate) fn env_i64(name: &str, default: i64) -> i64 {
    fleet_base::env_set(name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// One line to stdout. A closed pipe or pane (EPIPE: Rust ignores SIGPIPE, so println! would panic)
/// drops it, so the caller still finishes its work.
pub(crate) fn out_line(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// `s` as a count when it is all ASCII digits, none when empty or anything else.
pub(crate) fn count(s: &str) -> Option<i64> {
    agent_core::digits(s).then(|| s.parse().ok()).flatten()
}

/// Item `i` of a row or an argv, empty past its last, as a bash function reads `$i`.
pub(crate) fn nth(row: &[String], i: usize) -> &str {
    row.get(i).map_or("", String::as_str)
}

unsafe extern "C" {
    fn getuid() -> u32;
}

/// This process's real user id.
pub(crate) fn uid() -> u32 {
    // SAFETY: getuid takes nothing and cannot fail.
    unsafe { getuid() }
}

/// A tool's `main` and its `--version` line, with the `front` feature only (Cargo.toml).
pub mod front {
    /// Whether this build has the `front` feature: hub-core's build asserts it off.
    pub const FRONT: bool = cfg!(feature = "front");

    /// FNV-1a of this crate's, fleet-store's and fleet-base's sources at build time.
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
            ("profile.release.package.fleet-store", "incremental = true"),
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

    /// A raw print in bench, one on a thread started raw, or a program handed this stderr, escapes a kept run: hub-core would log it,
    /// and a verb would mix a store op's answer into its own.
    #[test]
    fn bench_prints_only_through_fleet_bases_stream() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bench");
        let raw = [
            concat!("print", "ln!("),
            concat!("print", "!("),
            concat!("io::", "stdin()"),
            concat!("io::", "stdout()"),
            concat!("thread::", "scope("),
            concat!("thread::", "spawn("),
            concat!("Stdio::", "inherit("),
        ];
        let mut dirs = vec![dir];
        let mut found = Vec::new();
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    found.extend(
                        text.lines()
                            .filter(|l| raw.iter().any(|r| l.contains(r)))
                            .map(|l| format!("{}: {}", p.display(), l.trim())),
                    );
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
