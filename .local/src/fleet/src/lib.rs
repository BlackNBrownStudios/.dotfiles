//! The fleet tools in Rust. Each tool keeps its old name as a `[[bin]]` and is ported verb by verb
//! (the strangler plan, `~/.agent/plans/_live/plesa-wlak-me-through-expressive-hamster.md`): its
//! front runs a ported verb natively and execs the bash entry for every other.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]

pub mod acct;
pub mod agent_agy;
pub mod agent_codex;
pub mod agent_web;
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
pub mod gh_app;
pub mod gh_run_wait;
pub mod gh_wrap;
pub mod git_creds;
pub mod hold;
pub mod holder_file;
pub mod host_ssh;
pub mod hosts;
pub mod judge;
pub mod judge_eval;
pub mod kept;
pub mod kinds;
pub mod land;
pub mod lane_runs;
pub mod layout_check;
pub mod lease;
pub mod lessons;
pub mod links_rules;
pub mod live_sessions;
pub mod lost_runner;
pub mod machine;
pub mod machine_mode_cli;
pub mod moved;
pub mod mqtt;
pub mod node;
pub mod opencode_db;
pub mod outcome_rows;
pub mod outcomes;
pub mod pane_guard;
pub mod panel;
pub mod planlinks;
pub mod planphase;
pub mod planrules;
pub mod plans;
pub mod pmap;
pub mod pr_ci;
pub mod pr_viewer;
pub mod presence;
pub mod procs;
pub mod projects_finder;
pub mod prompt;
pub mod proof;
pub mod propose;
pub mod quarantine_expiry;
pub mod questions;
pub mod queue;
pub mod release_cut;
pub mod release_state;
pub mod request;
pub mod requeue;
pub mod research;
pub mod retired;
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
pub mod steps;
pub mod stop_hook;
pub mod stop_reason;
pub mod stopped_line;
pub mod store;
pub mod store_fsck;
pub mod store_remote;
pub mod store_sync;
pub mod streaks;
pub mod switches;
pub mod termux_lease;
pub mod text;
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
pub mod wt;

/// How long a job's GitHub reads may wait out a rate limit (`GH_APP_WAIT_UNTIL`, .local/bin/gh): a spent budget
/// resets within the hour, so one hour covers any back-off. day-log's nightly reads and every deploy-step step use it.
pub const GH_WAIT_S: i64 = 3600; // mechanism: GitHub's budget window

/// The bash `die` of a front: TOOL's message on stderr, exit 2 (a usage or config error).
pub(crate) fn die(tool: &str, msg: &str) -> i32 {
    eprintln!("{tool}: {msg}");
    2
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

/// `s` as a count when it is all ASCII digits, none when empty or anything else.
pub(crate) fn count(s: &str) -> Option<i64> {
    agent_core::digits(s).then(|| s.parse().ok()).flatten()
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

thread_local! {
    /// The stdin and stdout of the op [`captured`] runs on this thread; None for a process run.
    static SCOPE: std::cell::RefCell<Option<(Vec<u8>, Vec<u8>)>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with `input` as the stdin [`held_input`] gives and what [`out`] writes held: the result
/// and the held bytes. Held per thread, so calls on different threads do not mix:
/// fleet-bench's kpi reads run side by side, where `kept`, which swaps the whole process's descriptors, cannot be used.
pub(crate) fn captured<R>(input: &[u8], f: impl FnOnce() -> R) -> (R, Vec<u8>) {
    let before = SCOPE.with(|s| s.replace(Some((input.to_vec(), Vec::new()))));
    let r = f();
    let (_, held) = SCOPE.with(|s| s.replace(before)).unwrap_or_default();
    (r, held)
}

/// The input of the enclosing [`captured`] call on this thread, None outside one.
pub(crate) fn held_input() -> Option<Vec<u8>> {
    SCOPE.with(|s| s.borrow().as_ref().map(|(i, _)| i.clone()))
}

/// The stdout a verb prints, written whole: a closed pipe is no error. Inside [`captured`] it is
/// held instead.
pub(crate) fn out(text: &str) {
    use std::io::Write;
    if put(text.as_bytes()) {
        return;
    }
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    let _ = o.flush();
}

/// Holds `bytes` when a [`captured`] call is running on this thread; false when none is.
pub(crate) fn put(bytes: &[u8]) -> bool {
    SCOPE.with(|s| {
        s.borrow_mut()
            .as_mut()
            .map(|(_, out)| out.extend_from_slice(bytes))
            .is_some()
    })
}

/// What a front needs: its own path, its bash folder and the verb type for every build; the
/// embedded hashes, the skew check and the `main`s only with the `front` feature (Cargo.toml).
pub mod front {
    use std::path::{Path, PathBuf};

    /// Whether this build has the `front` feature: hub-core's build asserts it off.
    pub const FRONT: bool = cfg!(feature = "front");

    /// FNV-1a of this crate's and fleet-base's sources at build time.
    #[cfg(feature = "front")]
    pub const SRC_HASH: &str = env!("FLEET_SRC_HASH");
    /// FNV-1a of a tool's bash (entry, then every `*.sh` beside it and in `lib/`) that this crate
    /// was built against; `None` for a name that is not a fleet tool. build.rs emits one per tool.
    #[cfg(feature = "front")]
    pub fn bash_hash(tool: &str) -> Option<&'static str> {
        match tool {
            "fleet-bench" => Some(env!("FLEET_BASH_HASH_FLEET_BENCH")),
            _ => None,
        }
    }

    /// The bash hash of the tool whose folder is `dir`, named like it.
    #[cfg(feature = "front")]
    fn built_against(dir: &Path) -> Result<&'static str, String> {
        let tool = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        bash_hash(tool).ok_or_else(|| format!("{} is not a fleet tool's folder", dir.display()))
    }

    /// `<tool> <version> src <hash> bash <hash>`: what `--version` prints, one line, so a node's
    /// build can be read and compared without running a verb.
    #[cfg(feature = "front")]
    pub fn version_line(tool: &str) -> String {
        format!(
            "{tool} {} src {SRC_HASH} bash {}",
            env!("CARGO_PKG_VERSION"),
            bash_hash(tool).unwrap_or("none")
        )
    }

    /// The bash tool's folder for a binary at `<root>/.local/src/target/release/<bin>`:
    /// `<root>/.local/src/<tool>`. Resolved from the binary itself, never from a path baked in at
    /// build time, so a CI artifact built in one checkout runs in another. `exe` is canonical.
    pub fn bash_dir(exe: &Path, tool: &str) -> Result<PathBuf, String> {
        let src = exe.ancestors().nth(3).ok_or_else(|| {
            format!(
                "{} is not under <checkout>/.local/src/target/release",
                exe.display()
            )
        })?;
        let dir = src.join(tool);
        if dir.join(tool).is_file() {
            Ok(dir)
        } else {
            Err(format!(
                "no bash entry at {}: this binary runs only from <checkout>/.local/src/target/release",
                dir.join(tool).display()
            ))
        }
    }

    /// `Some(now)` when the checkout's bash tool in `dir` hashes to `now`, not to the hash this
    /// binary was built against; `None` when they match. A native verb refuses on `Some`, since its
    /// port matches the bash it was built beside and no other.
    #[cfg(feature = "front")]
    pub fn skew(dir: &Path) -> Result<Option<String>, String> {
        let built = built_against(dir)?;
        let files =
            fleet_base::hash::bash_files(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let now = fleet_base::hash::tree_hash(dir, &files)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok((now != built).then_some(now))
    }

    /// The bash entry or this binary's checkout cannot be found (sysexits EX_CONFIG).
    #[cfg(feature = "front")]
    const EX_CONFIG: i32 = 78; // mechanism: the sysexits code, an exit contract
    /// The checkout's bash is not the bash this binary was built against: rebuild it.
    #[cfg(feature = "front")]
    const EX_STALE: i32 = 3; // mechanism: the exit contract fleet-node ready and the CI check read

    #[cfg(feature = "front")]
    fn die(tool: &str, code: i32, msg: &str) -> ! {
        eprintln!("{tool}: {msg}");
        std::process::exit(code)
    }

    /// Arguments as text, any bytes that are not UTF-8 replaced.
    #[cfg(feature = "front")]
    fn text(args: &[std::ffi::OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// The `main` of a tool with no bash behind it: `--version` prints the version line (`bash
    /// none`), and every other call is `run`'s, with the arguments as text.
    #[cfg(feature = "front")]
    pub fn main_native(tool: &str, run: fn(&[String]) -> i32) -> ! {
        let args = text(&std::env::args_os().skip(1).collect::<Vec<_>>());
        if args.len() == 1 && args[0] == "--version" {
            println!("{}", version_line(tool));
            std::process::exit(0);
        }
        std::process::exit(run(&args))
    }

    /// A native verb: its arguments after the verb's name, and its exit code.
    pub type Verb = fn(&[String]) -> i32;

    /// What a native verb returns for arguments the bash entry still answers: the call goes on to it.
    /// fleet-bench's kept answers use it, until P252 ports them.
    pub const ENTRY: i32 = -1; // mechanism: outside every exit code a process can give

    /// A tool's `main` with no native verb but `store`: see [`main_with`].
    #[cfg(feature = "front")]
    pub fn main(tool: &str, store: fn(&[String]) -> i32) -> ! {
        main_with(tool, store, &[])
    }

    /// The verb of `verbs` a call `args` runs and the words it gets: the one its first word names
    /// (`""` for a bare call), else `*`, a tool's default verb, with every word.
    #[cfg(feature = "front")]
    fn pick<'a>(
        verbs: &'a [(&str, Verb)],
        args: &'a [std::ffi::OsString],
    ) -> Option<(&'a Verb, &'a [std::ffi::OsString])> {
        let word = args
            .first()
            .map_or(std::ffi::OsStr::new(""), std::ffi::OsString::as_os_str);
        let named = verbs.iter().find(|(name, _)| word == *name);
        let named = named.map(|(_, verb)| (verb, args.get(1..).unwrap_or_default()));
        let any = verbs.iter().find(|(name, _)| *name == "*");
        named.or_else(|| any.map(|(_, verb)| (verb, args)))
    }

    /// A tool's `main`: `store ...` goes to `store` (what the bash wrappers call, so it never checks
    /// skew: a stale build fails its `--version`, which fleet-node ready and CI read, not every
    /// call); `--version` prints the version line and exits 3 on skew; a verb in `verbs` runs
    /// natively, after the skew check (its port matches the bash it was built beside and no other,
    /// so a stale binary refuses with exit 3 and the rebuild command, never answers from old logic),
    /// the one named `""` for a bare call, the one named `*` for any call no other verb names (`pick`;
    /// it may return `ENTRY`); every other call execs the bash entry with the same arguments, so the bash tool runs exactly
    /// as it did when the link pointed at it.
    #[cfg(feature = "front")]
    pub fn main_with(tool: &str, store: fn(&[String]) -> i32, verbs: &[(&str, Verb)]) -> ! {
        use std::os::unix::process::CommandExt;
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.first().is_some_and(|a| a == "store") {
            std::process::exit(store(&text(&args[1..])));
        }

        let exe = fleet_base::checkout::own_exe().unwrap_or_else(|e| {
            die(
                tool,
                EX_CONFIG,
                &format!("cannot resolve its own path: {e}"),
            )
        });
        let dir = bash_dir(&exe, tool).unwrap_or_else(|e| die(tool, EX_CONFIG, &e));
        let stale = |now: String| -> ! {
            die(
                tool,
                EX_STALE,
                &format!(
                    "built against bash {}, the checkout's is {now}: {}",
                    bash_hash(tool).unwrap_or("none"),
                    rebuild_hint(&dir)
                ),
            )
        };

        if args.len() == 1 && args[0] == "--version" {
            println!("{}", version_line(tool));
            match skew(&dir) {
                Ok(None) => std::process::exit(0),
                Ok(Some(now)) => stale(now),
                Err(e) => die(tool, EX_CONFIG, &e),
            }
        }

        if let Some((verb, rest)) = pick(verbs, &args) {
            match skew(&dir) {
                Ok(None) => match verb(&text(rest)) {
                    ENTRY => {}
                    rc => std::process::exit(rc),
                },
                Ok(Some(now)) => stale(now),
                Err(e) => die(tool, EX_CONFIG, &e),
            }
        }

        let entry = dir.join(tool);
        let err = std::process::Command::new(&entry).args(&args).exec();
        die(tool, 126, &format!("exec {}: {err}", entry.display()))
    }

    /// The command that rebuilds this binary against the checkout `dir` sits in.
    pub fn rebuild_hint(dir: &Path) -> String {
        format!(
            "cargo build --release --locked --manifest-path {}",
            dir.join("../fleet/Cargo.toml").display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::front;
    use fleet_base::hash;
    use fleet_base::test_util::{tool_checkout, write, Scratch};
    use std::path::Path;

    fn hash_of(dir: &Path) -> String {
        hash::tree_hash(dir, &hash::bash_files(dir).unwrap()).unwrap()
    }

    #[test]
    fn bash_dir_is_found_from_the_binary_in_its_checkout() {
        let s = Scratch::new("dir");
        let (dir, exe) = tool_checkout(&s.0);
        assert_eq!(front::bash_dir(&exe, "fleet-bench").unwrap(), dir);
    }

    #[test]
    fn bash_dir_refuses_a_binary_outside_a_checkout() {
        let s = Scratch::new("outside");
        let exe = s.0.join("bin/fleet-bench");
        write(&exe, "");
        let err = front::bash_dir(&exe, "fleet-bench").unwrap_err();
        assert!(err.contains("no bash entry"), "{err}");
    }

    #[test]
    fn skew_is_none_only_for_the_bash_this_crate_was_built_against() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fleet-bench");
        assert_eq!(front::skew(&here).unwrap(), None);
        let s = Scratch::new("skew");
        let (dir, _) = tool_checkout(&s.0);
        assert_eq!(front::skew(&dir).unwrap(), Some(hash_of(&dir)));
    }

    #[test]
    fn skew_refuses_a_folder_that_is_no_fleet_tool() {
        let s = Scratch::new("stranger");
        let dir = s.0.join("agent-stranger");
        write(&dir.join("agent-stranger"), "");
        write(&dir.join("lib/a.sh"), "");
        assert!(front::skew(&dir).unwrap_err().contains("not a fleet tool"));
    }

    #[test]
    fn skew_is_none_for_the_fleet_bench_it_was_built_against() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fleet-bench");
        assert_eq!(front::skew(&here).unwrap(), None);
    }

    #[test]
    fn version_line_names_both_hashes() {
        let v = front::version_line("fleet-bench");
        assert!(v.starts_with("fleet-bench "), "{v}");
        assert!(v.contains(&format!(" src {} ", front::SRC_HASH)), "{v}");
        let bash = front::bash_hash("fleet-bench").unwrap();
        assert!(v.ends_with(&format!(" bash {bash}")), "{v}");
        assert_eq!(front::SRC_HASH.len(), 16);
        assert_eq!(bash.len(), 16);
        assert!(
            front::version_line("fleet-triage").ends_with(" bash none"),
            "fleet-triage is all Rust since P299c"
        );
        assert!(
            front::version_line("fleet-dispatch").ends_with(" bash none"),
            "fleet-dispatch is all Rust since P239c"
        );
        assert_eq!(front::bash_hash("fleet-forge"), None);
        assert!(
            front::version_line("agent-ask").ends_with(" bash none"),
            "agent-ask is all Rust: no bash to be stale against"
        );
        assert_eq!(
            front::bash_hash("agent-queue"),
            None,
            "agent-queue is all Rust too"
        );
        assert!(front::version_line("fleet-shepherd").ends_with(" bash none"));
        assert!(front::version_line("claude-acct").ends_with(" bash none"));
        assert!(front::version_line("judge-eval").ends_with(" bash none"));
        assert!(front::version_line("agent-land").ends_with(" bash none"));
        assert!(front::version_line("fleet-sessions").ends_with(" bash none"));
        assert!(front::version_line("release-state").ends_with(" bash none"));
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
