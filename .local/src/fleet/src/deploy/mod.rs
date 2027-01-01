//! dotfiles-deploy, dotfiles-drift and skill-deploy: what the two stowed repos deploy into $HOME,
//! whether it resolves to its tracked source, and the repair. Ported from the bash tools of the same
//! names (P10); every message, exit code and environment variable they read is kept.
//!
//! The shared parts live here: the two checkouts and the skills dir (dotfiles-repos.sh), the machine
//! role (machine.env, which machine-role.sh reads for bash), stow's ignore rules, the relative link text stow writes (stow-link.sh, now the test oracle for it)
//! and the crate links of `.local/bin` (crate-links.sh). The other bash libs stay for bootstrap, which runs
//! before this front is built (fleet-bootstrap, the installer, dotfiles-autopull); every other bash caller
//! calls a verb here (`dotfiles-deploy link`, `stop-gone`).

pub mod classify;
pub mod drift;
pub mod ignore;
pub mod repair;
pub mod report;
pub mod skills;
pub mod stow;

#[cfg(test)]
mod tests;

use agent_core::forge::remote::git as git_text;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use report::cli;

/// `$HOME`, as the bash tools read it.
pub fn home() -> String {
    fleet_base::var("HOME")
}

/// The public checkout: `$DOTFILES`, else `~/.dotfiles`.
pub fn pub_repo() -> String {
    crate::var_or("DOTFILES", &format!("{}/.dotfiles", home()))
}

/// The private checkout: `$DOTFILES_PRIVATE`, else `~/.dotfiles-private`.
pub fn priv_repo() -> String {
    crate::var_or("DOTFILES_PRIVATE", &format!("{}/.dotfiles-private", home()))
}

/// The deployed skills dir: `$CLAUDE_SKILLS`, else `~/.claude/skills`.
pub fn skills_dir() -> String {
    crate::var_or("CLAUDE_SKILLS", &format!("{}/.claude/skills", home()))
}

/// `work` on a work machine: `$DOTFILES_MACHINE_ENV` (default `~/.config/dotfiles/machine.env`, the
/// file `.ai-rc` and machine-role.sh source) sets `DOTFILES_ROLE=work`. No file is a personal machine.
/// Err when the file is there but cannot be read, so a deploy tool refuses rather than guess.
pub fn is_work() -> Result<bool, String> {
    let env = crate::var_or(
        "DOTFILES_MACHINE_ENV",
        &format!("{}/.config/dotfiles/machine.env", home()),
    );
    match std::fs::read_to_string(&env) {
        Ok(text) => Ok(role(&text) == "work"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{env}: {e}")),
    }
}

/// The `DOTFILES_ROLE` a machine.env sets, as sourcing it would; empty when it sets none.
fn role(text: &str) -> String {
    agent_core::conf::kv(text, &["DOTFILES_ROLE"], &home())
        .remove("DOTFILES_ROLE")
        .unwrap_or_default()
}

/// The refusal a fleet deploy tool gives on a work machine, where work-deploy deploys: Some(exit).
/// A role it cannot read refuses too: a fleet deploy on a work machine is the harm to avoid.
pub fn refuse_work(tool: &str) -> Option<i32> {
    match is_work() {
        Ok(false) => None,
        Ok(true) => {
            eprintln!("{tool}: this is a work machine; work-deploy deploys it");
            Some(2)
        }
        Err(e) => {
            eprintln!("{tool}: cannot tell whether this is a work machine ({e}); nothing done");
            Some(2)
        }
    }
}

/// `git -C dir args`: its stdout when it exits 0, stderr dropped.
pub fn git(dir: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    match fleet_base::output(&mut cmd) {
        Ok(o) if o.status.success() => Some(o.stdout),
        _ => None,
    }
}

/// The NUL-separated records of a `-z` git listing, empty when git fails.
pub fn nul_records(out: Option<Vec<u8>>) -> Vec<String> {
    out.unwrap_or_default()
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|r| String::from_utf8_lossy(r).into_owned())
        .collect()
}

#[cfg(test)]
thread_local! {
    /// How many paths `real` resolved on this thread: what a deploy pass costs per deployed path.
    static REAL_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `readlink -f`, as text; empty when it cannot resolve.
pub fn real(p: impl AsRef<Path>) -> String {
    #[cfg(test)]
    REAL_CALLS.with(|n| n.set(n.get() + 1));
    crate::acct::link::readlink_f(p.as_ref())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `cd -P dir && pwd -P`: the physical dir, None when it is not one.
pub fn phys_dir(dir: impl AsRef<Path>) -> Option<String> {
    let d = dir.as_ref();
    let d = if d.as_os_str().is_empty() {
        Path::new("/")
    } else {
        d
    };
    d.canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned())
}

/// `[ -L p ]`.
pub fn is_link(p: impl AsRef<Path>) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// `[ -e p ] || [ -L p ]`: something is there, a dangling link included.
pub fn present(p: impl AsRef<Path>) -> bool {
    let p = p.as_ref();
    p.exists() || is_link(p)
}

/// `readlink p`: the link's text, None for no link.
pub fn link_text(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_link(p)
        .ok()
        .map(|t| t.to_string_lossy().into_owned())
}

/// `cmp -s a b`: both are readable files with the same bytes.
pub fn same_content(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// `dirname p`.
pub fn dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => t[..i].trim_end_matches('/').to_string(),
        None if p.starts_with('/') => "/".into(),
        None => ".".into(),
    }
}

pub use agent_core::names::basename;

/// is_repo_root: `dir` is a checkout's toplevel, not a directory inside one.
pub fn is_repo_root(dir: &str) -> bool {
    if !Path::new(dir).is_dir() {
        return false;
    }
    match git_text(dir, &["rev-parse", "--show-toplevel"]) {
        Some(top) if !top.is_empty() => real(&top) == real(dir),
        _ => false,
    }
}

/// `sort` of lines in the locale's collation.
pub fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| fleet_base::ere::collate(a, b));
    v
}

/// `stat -c %d p`, None when it cannot be read.
pub fn dev_of(p: impl AsRef<Path>) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.dev())
}

/// The permission bits of `p` (`stat -c %a`).
pub fn mode_of(p: impl AsRef<Path>) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .ok()
        .map(|m| m.permissions().mode() & 0o7777)
}

/// `mkdir -p dirname(p)`.
pub fn mkdir_parent(p: &str) -> bool {
    std::fs::create_dir_all(dirname(p)).is_ok()
}

/// `p` as a PathBuf.
pub fn pb(p: &str) -> PathBuf {
    PathBuf::from(p)
}

/// A help text: the bash tools printed their header comment; the text now lives beside the code.
pub fn print_help(text: &str) -> i32 {
    print!("{text}");
    0
}
