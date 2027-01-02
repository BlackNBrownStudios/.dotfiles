//! The rule for a lock file a killed git left in a store's .git: a git killed mid-write leaves its lock, and
//! every later write of that ref or index fails. dotfiles-autopull keeps the bash form of the same rule
//! (`.local/lib/git-locks.sh`), since it must pull while this crate's builds are broken.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

/// A lock older than this is a leftover when no process holds it open and no git runs in its checkout.
const DEAD_MIN: i64 = 10; // mechanism: longer than any git write holds a lock, git-locks.sh's GIT_LOCK_DEAD_MIN

/// Whether the process `comm` names is git.
fn is_git(comm: &str) -> bool {
    comm.trim_end() == "git"
}

/// Why `lk` stays on a host with no /proc (macOS), as `fuser` tells it, the bash form's rule; None when it is dead.
fn held_by_fuser(fuser: &str, lk: &Path, top: &Path) -> Option<String> {
    let shown = lk.display();
    let users = |p: &Path| {
        let o = fleet_base::output(Command::new(fuser).arg(p)).ok()?;
        let pids = String::from_utf8_lossy(&o.stdout).into_owned();
        Some(pids)
    };
    let (Some(open), Some(here)) = (users(lk), users(top)) else {
        return Some(format!(
            "{shown} is over {DEAD_MIN}m old, and with no fuser to check for a holder it stays"
        ));
    };
    if !open.trim().is_empty() {
        return Some(format!("{shown} is held by a running process, so it stays"));
    }
    let pid = here.split_whitespace().find(|pid| {
        let (_, comm) =
            fleet_base::code_and_out(Command::new("ps").args(["-o", "comm=", "-p", *pid]));
        is_git(comm.trim_end().rsplit('/').next().unwrap_or(""))
    })?;
    Some(format!(
        "{shown} stays while git runs in {} (pid {pid})",
        top.display()
    ))
}

/// Removes `lk` when it is dead; the line says what it did or why it stays, with true when it removed it.
/// An open file is not proof enough: `git commit -a` closes index.lock and keeps it while its editor is open,
/// so a git whose working directory is the checkout keeps it too.
pub(super) fn clear(lk: &Path) -> (bool, String) {
    let shown = lk.display();
    let Ok(m) = fs::metadata(lk) else {
        return (false, format!("{shown} is gone"));
    };
    let now = fleet_base::clock::now();
    if now - m.mtime() <= DEAD_MIN * 60 {
        return (
            false,
            format!("{shown} is under {DEAD_MIN}m old, so it stays"),
        );
    }
    let s = lk.to_string_lossy();
    let top = Path::new(s.split("/.git/").next().unwrap_or(&s));
    if !Path::new("/proc/self").exists() {
        if let Some(why) = held_by_fuser("fuser", lk, top) {
            return (false, why);
        }
    }
    if !fleet_store::queue::lock::openers(&[("lock", (m.dev(), m.ino()))], &[]).is_empty() {
        return (
            false,
            format!("{shown} is held by a running process, so it stays"),
        );
    }
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = e.file_name();
        let at = e.path();
        if fs::read_link(at.join("cwd")).is_ok_and(|c| c == top)
            && is_git(&fs::read_to_string(at.join("comm")).unwrap_or_default())
        {
            let (top, pid) = (top.display(), pid.to_string_lossy());
            return (
                false,
                format!("{shown} stays while git runs in {top} (pid {pid})"),
            );
        }
    }
    let at = fleet_base::clock::local_iso(m.mtime());
    let at = at.get(..19).unwrap_or(&at).replacen('T', " ", 1);
    match fs::remove_file(lk) {
        Ok(()) => (
            true,
            format!("removed {shown}, left at {at} by a git that no longer holds it"),
        ),
        Err(_) => (false, format!("{shown} is dead and could not be removed")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_young_lock_stays_and_an_old_unheld_one_goes() {
        let d = Scratch::new("git-lock");
        let lk = d.0.join(".git/index.lock");
        fs::create_dir_all(lk.parent().unwrap()).unwrap();
        fs::write(&lk, "").unwrap();
        let (gone, why) = clear(&lk);
        assert!(
            !gone && why.ends_with("is under 10m old, so it stays"),
            "{why}"
        );
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(&lk)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let (gone, why) = clear(&lk);
        assert!(
            gone && why.contains("by a git that no longer holds it"),
            "{why}"
        );
        assert!(!lk.exists());
    }

    #[test]
    fn with_no_proc_fuser_decides_and_a_host_with_neither_keeps_the_lock() {
        let d = Scratch::new("git-lock-fuser");
        let (lk, top) = (d.0.join(".git/index.lock"), d.0.as_path());
        let fuser = d.0.join("fuser");
        let f = fuser.to_string_lossy().into_owned();
        let why = held_by_fuser("no-such-fuser", &lk, top).unwrap();
        assert!(why.contains("with no fuser to check"), "{why}");
        agent_core::exec_stub::write_exec(&fuser, "#!/bin/sh\necho 1\n");
        let why = held_by_fuser(&f, &lk, top).unwrap();
        assert!(why.contains("is held by a running process"), "{why}");
        agent_core::exec_stub::write_exec(&fuser, "#!/bin/sh\nexit 1\n");
        assert_eq!(held_by_fuser(&f, &lk, top), None);
    }

    #[test]
    fn only_git_counts_as_a_git() {
        assert!(is_git("git\n"));
        assert!(!is_git("gitk\n"));
    }
}
