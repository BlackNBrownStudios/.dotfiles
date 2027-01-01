//! `agent-core autopull <verb>`: dotfiles-autopull's attach, relink and restart steps. The pull, the
//! builds, the locks and the build-slot warm-ups stay in the bash (`.local/bin/dotfiles-autopull`): they
//! are what repairs a host whose binaries a bad merge broke, this binary included. Every verb is
//! fail-soft: it says what it did or could not do on stdout (each line also in the pass's log) and
//! exits 0; only a bad call exits [`fleet_base::EX_USAGE`].
//!
//! - `attach <step>...`: the steps in order, each one line when it changed something or failed:
//!   `missing` (dotfiles-deploy --apply --missing, then the user manager reload and the units whose
//!   file is back), `wanted` (timers and path units a stow after boot left inactive), `skills`
//!   (skill-deploy), `runners` (a persistent agentctl runner older than its script), `timers`
//!   (agentctl reload --if-stale), `ai-config` (`agent-core ai-sync` when one of its inputs moved). A work machine's work-deploy stays in the bash: it builds no Rust.
//! - `restart`: the binary paths on stdin, as the build rounds list them: a running unit older than its
//!   binary is restarted and its .local/bin/<unit>-deploy-check run, and a tmux pane whose own process runs a
//!   replaced binary is respawned.
//! - `pane-bins`: the name of each binary a tmux pane's root process runs from a build of the public
//!   checkout, one a line: the after round builds those first (ar-12390).
//! - `served-crates`: the crate lines on stdin (rust_crates') whose binary a pane root or an active
//!   `<bin>.service` user unit runs, each once, in order (served.rs; served.sh orders the after round by them).
//! - `relink`: "<name><TAB><built path>" lines on stdin, the installer's tools with no home link, each
//!   linked once built; then each home link into a workspace member's old target moved to the
//!   workspace's build, and those old targets deleted once nothing points into them.
//!
//! The bash exports what both sides read: `DOTFILES` (the stowed public checkout),
//! `DOTFILES_AUTOPULL_BIN`, `DOTFILES_AUTOPULL_BUILD_DIR` and `DOTFILES_AUTOPULL_LOG`.

mod attach;
mod crates;
mod relink;
mod restart;
mod served;
mod units;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::usage;

/// What every step reads: the stowed public checkout, the home, the tool links, the build tree, the
/// log.
pub(crate) struct Ctx {
    home: PathBuf,
    public: PathBuf,
    bin_dir: PathBuf,
    build_dir: PathBuf,
    log: PathBuf,
}

impl Ctx {
    fn from_env() -> Result<Ctx, String> {
        let need = |k: &str| {
            crate::env_set(k)
                .map(PathBuf::from)
                .ok_or_else(|| format!("{k} is unset (dotfiles-autopull exports it)"))
        };
        Ok(Ctx {
            home: need("HOME")?,
            public: need("DOTFILES")?,
            bin_dir: need("DOTFILES_AUTOPULL_BIN")?,
            build_dir: need("DOTFILES_AUTOPULL_BUILD_DIR")?,
            log: need("DOTFILES_AUTOPULL_LOG")?,
        })
    }

    /// One `[YYYY-MM-DD HH:MM:SS] <line>` in the log; a log that cannot be written loses the line.
    fn log(&self, line: &str) {
        let stamp =
            fleet_base::clock::local_is(fleet_base::clock::now_f64() as i64).replacen('T', " ", 1);
        let stamp = stamp.get(..19).unwrap_or(&stamp);
        self.append(&format!("[{stamp}] {line}\n"));
    }

    /// `text` at the end of the log, its dir made first; a log that cannot be written says so.
    fn append(&self, text: &str) {
        if let Some(dir) = self.log.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        agent_core::files::report_write(&self.log, agent_core::files::append(&self.log, text));
    }

    /// Print the line and log it.
    fn announce(&self, line: &str) {
        self.log(line);
        println!("{line}");
    }

    /// A failed step's report in the log: its last 40 lines, indented.
    fn report(&self, cmd: &str, rc: i32, out: &str) {
        self.log(&format!("{cmd} exited {rc}, its report:"));
        let lines: Vec<&str> = out.lines().collect();
        let tail = &lines[lines.len().saturating_sub(REPORT_LINES)..];
        self.append(
            &tail
                .iter()
                .map(|l| format!("    {l}\n"))
                .collect::<String>(),
        );
    }

    /// `path` with the home written `~`.
    fn tilde(&self, path: &Path) -> String {
        agent_core::paths::tilde_in(&self.home, path)
    }

    /// "report in ~/.cache/dotfiles-autopull/autopull.log", the tail every failure line ends with.
    fn report_in(&self) -> String {
        format!("report in {}", self.tilde(&self.log))
    }
}

/// Lines of a failed step's output the log keeps.
const REPORT_LINES: usize = 40; // mechanism: as the bash's log_report kept

/// A guard on a hung step, never a budget: a deploy, or a child of the ai-config sync.
pub(super) const DEPLOY_SECS: u64 = 120; // mechanism: a guard on a hung deploy

/// `timeout <secs> <prog> <args>`, or the call uncapped where there is no timeout (macOS): a guard on
/// a hung step, never a budget.
pub(super) fn capped(secs: u64, prog: &str, args: &[&str]) -> Command {
    if crate::which("timeout").is_some() {
        let mut c = Command::new("timeout");
        c.arg(secs.to_string()).arg(prog).args(args);
        c
    } else {
        let mut c = Command::new(prog);
        c.args(args);
        c
    }
}

/// Run `cmd` with stdin closed, stdout and stderr merged as `2>&1` reads them: its exit as bash reads
/// it (127 when it could not start) and its output, trailing newlines trimmed as `$(...)` trims them.
pub(super) fn merged(cmd: &mut Command) -> (i32, String) {
    let Ok((mut r, w)) = std::io::pipe() else {
        return (127, String::new());
    };
    let Ok(w2) = w.try_clone() else {
        return (127, String::new());
    };
    cmd.stdin(Stdio::null()).stdout(w).stderr(w2);
    let child = fleet_base::spawn(cmd);
    // The writers go with the command, so the read below ends when the child and its children exit.
    *cmd = Command::new("true");
    let Ok(mut child) = child else {
        return (127, String::new());
    };
    let mut buf = Vec::new();
    let _ = r.read_to_end(&mut buf);
    let rc = child.wait().map(crate::rc_of).unwrap_or(1);
    let out = String::from_utf8_lossy(&buf);
    (rc, out.trim_end_matches('\n').to_string())
}

/// Run `cmd` with stdin closed and stderr dropped: whether it exited 0, and its stdout.
fn quiet(cmd: &mut Command) -> (bool, String) {
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    match fleet_base::output(cmd) {
        Ok(o) => (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (false, String::new()),
    }
}

/// The last line of `out`, empty when it has none.
fn last_line(out: &str) -> &str {
    out.lines().last().unwrap_or("")
}

use agent_core::paths::base_name as base;

/// The entries of `dir`, sorted, as a glob `dir/*` lists them (dot files included only when `dots`).
fn entries(dir: &Path, dots: bool) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| dots || !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let ctx = || {
        Ctx::from_env().map_err(|e| {
            eprintln!("agent-core: autopull: {e}");
            fleet_base::EX_USAGE
        })
    };
    match a.as_slice() {
        ["attach", steps @ ..] if !steps.is_empty() => {
            if let Some(bad) = steps.iter().find(|s| !attach::STEPS.contains(*s)) {
                return usage(&format!(
                    "autopull: attach: unknown step '{bad}' (steps: {})",
                    attach::STEPS.join(", ")
                ));
            }
            match ctx() {
                Ok(c) => {
                    for s in steps {
                        attach::step(&c, s);
                    }
                    0
                }
                Err(rc) => rc,
            }
        }
        [verb @ ("restart" | "relink")] => ctx().map_or_else(
            |rc| rc,
            |c| {
                let input = crate::stdin();
                if *verb == "restart" {
                    restart::run(&c, &input)
                } else {
                    relink::run(&c, &input)
                }
                0
            },
        ),
        ["pane-bins"] => ctx().map_or_else(
            |rc| rc,
            |c| {
                for b in restart::pane_bins(&c) {
                    println!("{b}");
                }
                0
            },
        ),
        ["served-crates"] => ctx().map_or_else(
            |rc| rc,
            |c| {
                served::run(&c, &crate::stdin());
                0
            },
        ),
        [] => usage("autopull: no verb"),
        _ => usage("autopull: attach STEP... | restart | relink | pane-bins | served-crates"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_keeps_both_streams_and_the_exit() {
        let (rc, out) = merged(Command::new("sh").args(["-c", "echo out; echo err >&2; exit 3"]));
        assert_eq!(rc, 3);
        assert!(out.contains("out") && out.contains("err"), "{out}");
        assert!(!out.ends_with('\n'));
    }

    #[test]
    fn merged_reads_a_missing_program_as_127() {
        assert_eq!(merged(&mut Command::new("/nonexistent/prog")).0, 127);
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        let code = |a: &[&str]| run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["attach"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["attach", "nope"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["pull"]), fleet_base::EX_USAGE);
    }
}
