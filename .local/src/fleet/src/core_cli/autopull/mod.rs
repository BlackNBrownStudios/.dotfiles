//! `agent-core autopull <verb>`: dotfiles-autopull's attach, relink and restart steps. The pull, the
//! builds, the locks and the build-slot warm-ups stay in the bash (`.local/bin/dotfiles-autopull`): they
//! are what repairs a host whose binaries a bad merge broke, this binary included. Every verb is
//! fail-soft: it says what it did or could not do on stdout (each line also in the pass's log) and
//! exits 0; only a bad call exits [`crate::EX_USAGE`].
//!
//! - `attach <step>...`: the steps in order, each one line when it changed something or failed:
//!   `missing` (dotfiles-deploy --apply --missing, then the user manager reload and the units whose
//!   file is back), `wanted` (timers and path units a stow after boot left inactive), `skills`
//!   (skill-deploy), `runners` (a persistent agentctl runner older than its script), `timers`
//!   (agentctl reload --if-stale). A work machine's work-deploy stays in the bash: it builds no Rust.
//! - `restart`: the binary paths on stdin, as the build rounds list them: a running unit older than its
//!   binary is restarted and its crate's deploy-check run, and a tmux pane whose own process runs a
//!   replaced binary is respawned.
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
mod units;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::usage;

/// What every step reads: the stowed public checkout, the home, the tool links, the build tree, the
/// log and the shared bash libs (tmux-servers.sh, the one tmux server list).
pub(crate) struct Ctx {
    home: PathBuf,
    public: PathBuf,
    bin_dir: PathBuf,
    build_dir: PathBuf,
    log: PathBuf,
    libs: Option<PathBuf>,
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
            libs: crate::front::local().ok().map(|l| l.join("lib")),
        })
    }

    /// One `[YYYY-MM-DD HH:MM:SS] <line>` in the log; a log that cannot be written loses the line.
    fn log(&self, line: &str) {
        use std::io::Write;
        if let Some(dir) = self.log.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let now = crate::clock::now_f64() as i64;
        let stamp = crate::clock::local_is(now).replacen('T', " ", 1);
        let stamp = stamp.get(..19).unwrap_or(&stamp);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
        {
            let _ = writeln!(f, "[{stamp}] {line}");
        }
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
        let body: String = tail.iter().map(|l| format!("    {l}\n")).collect();
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
        {
            let _ = f.write_all(body.as_bytes());
        }
    }

    /// `path` with the home written `~`.
    fn tilde(&self, path: &Path) -> String {
        let s = path.display().to_string();
        match s.strip_prefix(&*self.home.to_string_lossy()) {
            Some(rest) => format!("~{rest}"),
            None => s,
        }
    }

    /// "report in ~/.cache/dotfiles-autopull/autopull.log", the tail every failure line ends with.
    fn report_in(&self) -> String {
        format!("report in {}", self.tilde(&self.log))
    }
}

/// Lines of a failed step's output the log keeps.
const REPORT_LINES: usize = 40; // mechanism: as the bash's log_report kept

/// `timeout <secs> <prog> <args>`, or the call uncapped where there is no timeout (macOS): a guard on
/// a hung step, never a budget.
fn capped(secs: u64, prog: &str, args: &[&str]) -> Command {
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
fn merged(cmd: &mut Command) -> (i32, String) {
    let Ok((mut r, w)) = std::io::pipe() else {
        return (127, String::new());
    };
    let Ok(w2) = w.try_clone() else {
        return (127, String::new());
    };
    cmd.stdin(Stdio::null()).stdout(w).stderr(w2);
    let child = crate::spawn(cmd);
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
    match crate::output(cmd) {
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

/// `${NAME:-default}` as seconds.
fn secs(name: &str, default: u64) -> u64 {
    crate::env_set(name)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A path as `readlink -f` resolves it: every link followed, the last part allowed to be missing.
fn resolve(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = std::fs::canonicalize(p) {
        return Some(c);
    }
    let parent = std::fs::canonicalize(p.parent()?).ok()?;
    Some(parent.join(p.file_name()?))
}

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
            crate::EX_USAGE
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
        ["restart"] => match ctx() {
            Ok(c) => {
                restart::run(&c, &crate::stdin());
                0
            }
            Err(rc) => rc,
        },
        ["relink"] => match ctx() {
            Ok(c) => {
                relink::run(&c, &crate::stdin());
                0
            }
            Err(rc) => rc,
        },
        [] => usage("autopull: no verb"),
        _ => usage("autopull: attach STEP... | restart | relink"),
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
    fn resolve_allows_a_missing_last_part() {
        let d = std::env::temp_dir();
        let p = d.join("autopull-resolve-missing-file");
        assert_eq!(
            resolve(&p),
            Some(
                std::fs::canonicalize(&d)
                    .unwrap()
                    .join("autopull-resolve-missing-file")
            )
        );
        assert_eq!(resolve(Path::new("/nonexistent-dir/x")), None);
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        let code = |a: &[&str]| run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(code(&[]), crate::EX_USAGE);
        assert_eq!(code(&["attach"]), crate::EX_USAGE);
        assert_eq!(code(&["attach", "nope"]), crate::EX_USAGE);
        assert_eq!(code(&["pull"]), crate::EX_USAGE);
    }
}
