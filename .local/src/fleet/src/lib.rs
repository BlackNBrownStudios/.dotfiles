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
pub mod bench;
pub mod bench_store;
pub mod board_keys;
pub mod budget;
pub mod call;
pub mod calls;
pub mod checkout_work;
pub mod claude_end;
pub mod claude_status;
pub mod clock;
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
pub mod dispatch;
pub mod dispatch_conf;
pub mod dispatch_constants;
pub mod docs_cleanup;
pub mod ere;
pub mod figure;
pub mod fleet_agent;
pub mod fleet_view;
pub mod forge;
pub mod hash;
pub mod host_ssh;
pub mod hosts;
pub mod json;
pub mod jsonl;
pub mod judge;
pub mod judge_eval;
pub mod kept;
pub mod kinds;
pub mod land;
pub mod lane_runs;
pub mod layout_check;
pub mod lessons;
pub mod links_rules;
pub mod live_sessions;
pub mod lost_runner;
pub mod machine;
pub mod moved;
pub mod node;
pub mod outcome_rows;
pub mod outcomes;
pub mod pane_guard;
pub mod panel;
pub mod planlinks;
pub mod planrules;
pub mod plans;
pub mod pmap;
pub mod pr_ci;
pub mod pr_viewer;
pub mod presence;
pub mod procs;
pub mod projects_finder;
pub mod prompt;
pub mod promtext;
pub mod proof;
pub mod quarantine_expiry;
pub mod questions;
pub mod queue;
pub mod release_state;
pub mod request;
pub mod retired;
pub mod row_tags;
pub mod run;
pub mod runtypes;
pub mod said;
pub mod sandbox;
pub mod schedules;
pub mod session_outcomes;
pub mod session_registry;
pub mod session_snapshot;
pub mod sessions;
pub mod sha1;
pub mod sha256;
pub mod shepherd;
pub mod signals;
pub mod sms;
pub mod stage_check;
pub mod stage_hold;
pub mod steps;
pub mod stopped_line;
pub mod store;
pub mod store_fsck;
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
pub mod web_check;
pub mod wind_down;
pub mod wt;

/// The usage error (sysexits EX_USAGE), every front's: at the crate root, so naming it pulls in no
/// other module.
pub const EX_USAGE: i32 = 64; // mechanism: the sysexits code, an exit contract
pub const EX_TEMPFAIL: i32 = 75; // mechanism: sysexits, a lock or a turn that stayed busy

/// How long a spawn keeps retrying an exec that fails with ETXTBSY, and its first and longest
/// pause: the busy window is one fork-to-exec of another thread, short unless that thread is
/// descheduled on a loaded box, so the pauses double up to the longest until the budget is spent.
const BUSY_BUDGET: std::time::Duration = std::time::Duration::from_secs(5); // mechanism: outlasts a descheduled fork on a loaded CI box
const BUSY_PAUSE: std::time::Duration = std::time::Duration::from_micros(100); // mechanism: one fork-to-exec is microseconds
const BUSY_PAUSE_MAX: std::time::Duration = std::time::Duration::from_millis(50); // mechanism: caps the doubling below a scheduler tick or two

/// `spawn()` again while it fails with ETXTBSY, until `budget` is spent: a thread that forked while
/// the program was open for writing holds it busy until its child execs, an event no API reports
/// (notes-cli's tests retry the same race). Every spawn of a program goes through it on purpose, the
/// shipped binaries' too: a tool being reinstalled is the same race as a test's fresh stub. Past the
/// budget the last error is returned, so the caller reports the program as it would any failed exec.
pub(crate) fn busy_retry<T>(
    budget: std::time::Duration,
    mut spawn: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let start = std::time::Instant::now();
    let mut pause = BUSY_PAUSE;
    loop {
        match spawn() {
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && start.elapsed() < budget =>
            {
                std::thread::sleep(pause);
                pause = (pause * 2).min(BUSY_PAUSE_MAX);
            }
            r => return r,
        }
    }
}

/// `cmd.output()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub(crate) fn output(cmd: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    #[cfg(test)]
    if let Some(o) = test_util::calls::ran(cmd) {
        return Ok(o);
    }
    busy_retry(BUSY_BUDGET, || cmd.output())
}

/// The bash `die` of a front: TOOL's message on stderr, exit 2 (a usage or config error).
pub(crate) fn die(tool: &str, msg: &str) -> i32 {
    eprintln!("{tool}: {msg}");
    2
}

/// The project registry, None when it cannot be read.
pub(crate) fn registry() -> Option<project_map::Registry> {
    project_map::Registry::from_path(&map_path())
}

/// The project map's path, its variables read through [`var`], so a test's scripted variables reach it.
pub(crate) fn map_path() -> std::path::PathBuf {
    project_map::map_path_by(var)
}

/// A command's exit code and stdout: 1 for one a signal ended, 127 and no output for one that
/// could not start.
pub(crate) fn code_and_out(cmd: &mut std::process::Command) -> (i32, String) {
    match output(cmd) {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (127, String::new()),
    }
}

/// When `p` last changed, None when it cannot be read.
pub fn mtime(p: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// All of stdin as text for a verb that takes no [`Call`]: an unreadable stdin reads as empty, as `$(cat)`
/// over a closed one did, and a byte that is not UTF-8 reads as a replacement character, which no word
/// match takes for a letter.
pub(crate) fn stdin() -> String {
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut b);
    String::from_utf8_lossy(&b).into_owned()
}

/// `cmd.spawn()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub(crate) fn spawn(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    busy_retry(BUSY_BUDGET, || cmd.spawn())
}

/// `cmd.status()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub(crate) fn status(cmd: &mut std::process::Command) -> std::io::Result<std::process::ExitStatus> {
    busy_retry(BUSY_BUDGET, || cmd.status())
}

/// `$k`, empty when unset or not unicode. A test's held script may set it for its own thread (`test_util::calls`).
pub(crate) fn var(k: &str) -> String {
    #[cfg(test)]
    if let Some(v) = test_util::calls::var(k) {
        return v;
    }
    std::env::var(k).unwrap_or_default()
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
    Some(var(name)).filter(|v| !v.is_empty())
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
/// and the held bytes. Held per thread, so calls on different threads do not mix.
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

/// Field `i` of a tab-separated row, as awk -F'\t' reads it (empty past the last).
pub(crate) fn field(row: &str, i: usize) -> &str {
    row.split('\t').nth(i).unwrap_or("")
}

/// What a front needs: its own path, its bash folder and the verb type for every build; the
/// embedded hashes, the skew check and the `main`s only with the `front` feature (Cargo.toml).
pub mod front {
    use std::path::{Path, PathBuf};

    /// Whether this build has the `front` feature: hub-core's build asserts it off.
    pub const FRONT: bool = cfg!(feature = "front");

    /// FNV-1a of this crate's sources at build time.
    #[cfg(feature = "front")]
    pub const SRC_HASH: &str = env!("FLEET_SRC_HASH");
    /// FNV-1a of a tool's bash (entry, then every `*.sh` beside it and in `lib/`) that this crate
    /// was built against; `None` for a name that is not a fleet tool. build.rs emits one per tool.
    #[cfg(feature = "front")]
    pub fn bash_hash(tool: &str) -> Option<&'static str> {
        match tool {
            "fleet-bench" => Some(env!("FLEET_BASH_HASH_FLEET_BENCH")),
            "fleet-dispatch" => Some(env!("FLEET_BASH_HASH_FLEET_DISPATCH")),
            "fleet-triage" => Some(env!("FLEET_BASH_HASH_FLEET_TRIAGE")),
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

    /// This binary's file, to run it again: Err once a deploy removed it, so a caller can fall back
    /// to the tool on PATH. A caller that only finds its checkout by the path reads [`own_path`].
    pub fn own_exe() -> std::io::Result<PathBuf> {
        own_path()?.canonicalize()
    }

    /// Where this binary is or was, canonical: how a run finds its checkout. A deploy can remove the
    /// file under a long run, which must still find it (ar-11429: a merge queue wait whose target
    /// folder went could not write its item).
    #[allow(clippy::disallowed_methods)] // the one reader of current_exe, which strips the suffix
    pub fn own_path() -> std::io::Result<PathBuf> {
        exe_path(&std::env::current_exe()?)
    }

    /// The path in `/proc/self/exe`'s text, which reads `<path> (deleted)` once the file is replaced
    /// or removed under a running process. That path is canonical already and may name nothing now.
    pub(super) fn exe_path(exe: &Path) -> std::io::Result<PathBuf> {
        match exe.to_string_lossy().strip_suffix(" (deleted)") {
            Some(gone) => Ok(PathBuf::from(gone)),
            None => exe.canonicalize(),
        }
    }

    /// `<checkout>/.local`, from this binary at `<checkout>/.local/src/target/release/<bin>`:
    /// the shared bash libs sit in its `lib/`. Resolved from the binary, as `bash_dir` resolves a tool.
    pub fn local() -> Result<PathBuf, String> {
        local_of(&own_path().map_err(|e| format!("cannot resolve its own path: {e}"))?)
    }

    /// [`local`] of the binary at `exe`.
    pub fn local_of(exe: &Path) -> Result<PathBuf, String> {
        match exe.ancestors().nth(4) {
            Some(l) if l.join("lib").is_dir() => Ok(l.to_path_buf()),
            _ => Err(format!(
                "{} is not under <checkout>/.local/src/target/release, so no shared lib can be found",
                exe.display()
            )),
        }
    }

    /// The settings layer of this binary's checkout; Err says why.
    pub fn settings() -> Result<agent_core::settings::Settings, String> {
        agent_core::settings::Settings::from_env(&agent_core::settings::checkout(&local()?))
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
        let files = crate::hash::bash_files(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let now =
            crate::hash::tree_hash(dir, &files).map_err(|e| format!("{}: {e}", dir.display()))?;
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

        let exe = own_exe().unwrap_or_else(|e| {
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
pub(crate) mod test_util {
    pub mod calls;
    pub mod sub;

    use std::fs;
    use std::path::{Path, PathBuf};

    /// A fresh scratch dir per call, removed on drop. A process-wide count makes each path its own, so a
    /// helper that several parallel tests call with one `name` (bench::models `rt()`) never has its dir
    /// removed by another test's drop while it reads (PR #6057's red).
    pub struct Scratch(pub PathBuf);
    impl Scratch {
        pub fn new(name: &str) -> Self {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("fleet-test-{}-{n}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Scratch(p.canonicalize().unwrap())
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The shipped time-use.conf, as the panel and fleet-sessions read it.
    pub const TIME_USE_CONF: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.config/agent-panel/time-use.conf"
    );

    pub fn write(p: &Path, body: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    /// A command at `<dir>/stub` that appends its words to `<dir>/stub.log`, prints `out` and exits
    /// `rc`; its path, for a setting that names a command (`AGENT_ASK_QUEUE_CMD`).
    pub fn logging_stub(dir: &Path, rc: i32, out: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let (cmd, log, body) = (dir.join("stub"), dir.join("stub.log"), dir.join("stub.out"));
        write(&body, out);
        let script = format!(
            "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>'{}'\ncat '{}'\nexit {rc}\n",
            log.display(),
            body.display()
        );
        write(&cmd, &script);
        fs::set_permissions(&cmd, fs::Permissions::from_mode(0o755)).unwrap();
        cmd.to_string_lossy().into_owned()
    }

    /// The words of the last call to [`logging_stub`] in `dir`.
    pub fn stub_last_call(dir: &Path) -> String {
        let log = fs::read_to_string(dir.join("stub.log")).unwrap_or_default();
        log.lines().last().unwrap_or_default().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::busy_retry;
    use std::io::{Error, ErrorKind};
    use std::time::Duration;

    #[test]
    fn a_busy_exec_is_retried_until_it_starts_and_other_errors_are_not() {
        let mut n = 0;
        let r = busy_retry(Duration::from_secs(5), || {
            n += 1;
            if n < 3 {
                Err(Error::from(ErrorKind::ExecutableFileBusy))
            } else {
                Ok(n)
            }
        });
        assert_eq!(r.unwrap(), 3);
        // NEGATIVE CONTROL: a missing program fails at once, with no retry.
        let mut n = 0;
        let r: std::io::Result<()> = busy_retry(Duration::from_secs(5), || {
            n += 1;
            Err(Error::from(ErrorKind::NotFound))
        });
        assert_eq!((r.unwrap_err().kind(), n), (ErrorKind::NotFound, 1));
    }

    #[test]
    fn a_program_busy_past_the_budget_returns_its_error() {
        let mut n = 0;
        let r: std::io::Result<()> = busy_retry(Duration::ZERO, || {
            n += 1;
            Err(Error::from(ErrorKind::ExecutableFileBusy))
        });
        assert_eq!(
            (r.unwrap_err().kind(), n),
            (ErrorKind::ExecutableFileBusy, 1)
        );
    }

    use super::test_util::{write, Scratch};
    use super::{front, hash};
    use std::fs;
    use std::path::{Path, PathBuf};

    /// `<root>/.local/src/fleet-bench/{fleet-bench,lib/a.sh,lib/b.sh}`, and the path the binary
    /// would have in the same checkout.
    fn checkout(root: &Path) -> (PathBuf, PathBuf) {
        let dir = root.join(".local/src/fleet-bench");
        write(&dir.join("fleet-bench"), "#!/usr/bin/env bash\n");
        write(&dir.join("lib/b.sh"), "b\n");
        write(&dir.join("lib/a.sh"), "a\n");
        write(&dir.join("lib/notes.md"), "not a source\n");
        let exe = root.join(".local/src/target/release/fleet-bench");
        write(&exe, "");
        (dir, exe)
    }

    #[test]
    fn a_binary_deleted_under_its_run_still_names_its_path_and_checkout() {
        let s = Scratch::new("deleted");
        let (_, exe) = checkout(&s.0);
        fs::create_dir_all(s.0.join(".local/lib")).unwrap();
        assert_eq!(front::exe_path(&exe).unwrap(), exe);
        fs::remove_dir_all(s.0.join(".local/src/target")).unwrap();
        let gone = PathBuf::from(format!("{} (deleted)", exe.display()));
        assert_eq!(front::exe_path(&gone).unwrap(), exe);
        assert_eq!(front::local_of(&exe).unwrap(), s.0.join(".local"));
        // NEGATIVE CONTROL: a path the kernel does not call deleted must exist
        assert!(front::exe_path(&exe).is_err());
    }

    fn hash_of(dir: &Path) -> String {
        hash::tree_hash(dir, &hash::bash_files(dir).unwrap()).unwrap()
    }

    #[test]
    fn bash_files_is_the_entry_then_sorted_shell_libs() {
        let s = Scratch::new("files");
        let (dir, _) = checkout(&s.0);
        let names: Vec<_> = hash::bash_files(&dir)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["fleet-bench", "lib/a.sh", "lib/b.sh"]);
    }

    #[test]
    fn a_missing_entry_is_an_error_not_an_empty_tree() {
        let s = Scratch::new("noentry");
        fs::create_dir_all(s.0.join("lib")).unwrap();
        assert!(hash::bash_files(&s.0).is_err());
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "the test renames a source file")]
    fn the_hash_moves_on_an_edit_a_rename_and_a_new_lib_and_not_on_another_file() {
        let s = Scratch::new("hash");
        let (dir, _) = checkout(&s.0);
        let base = hash_of(&dir);
        write(&dir.join("lib/notes.md"), "edited, still not a source\n");
        assert_eq!(hash_of(&dir), base, "a non-.sh file is not a source");
        write(&dir.join("lib/a.sh"), "a2\n");
        let edited = hash_of(&dir);
        assert_ne!(edited, base);
        fs::rename(dir.join("lib/a.sh"), dir.join("lib/c.sh")).unwrap();
        assert_ne!(hash_of(&dir), edited, "a rename changes the hash");
        write(&dir.join("lib/d.sh"), "");
        let four = hash_of(&dir);
        fs::remove_file(dir.join("lib/d.sh")).unwrap();
        assert_ne!(hash_of(&dir), four, "an empty new lib changes the hash");
    }

    #[test]
    fn the_hash_is_the_same_in_any_checkout() {
        let a = Scratch::new("same-a");
        let b = Scratch::new("same-b");
        assert_eq!(hash_of(&checkout(&a.0).0), hash_of(&checkout(&b.0).0));
    }

    #[test]
    fn bash_dir_is_found_from_the_binary_in_its_checkout() {
        let s = Scratch::new("dir");
        let (dir, exe) = checkout(&s.0);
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
        let (dir, _) = checkout(&s.0);
        assert_eq!(front::skew(&dir).unwrap(), Some(hash_of(&dir)));
    }

    #[test]
    fn a_tool_hashes_the_shell_beside_its_entry_as_well_as_its_libs() {
        let s = Scratch::new("top");
        let dir = s.0.join("claude-acct");
        write(&dir.join("claude-acct"), "entry\n");
        write(&dir.join("park-ci.sh"), "p\n");
        write(&dir.join("lib/core.sh"), "c\n");
        write(&dir.join("README.md"), "docs\n");
        let names: Vec<_> = hash::bash_files(&dir)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["claude-acct", "lib/core.sh", "park-ci.sh"]);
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
        for other in ["fleet-dispatch", "fleet-triage"] {
            assert_ne!(Some(bash), front::bash_hash(other), "one hash a tool");
        }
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
}
