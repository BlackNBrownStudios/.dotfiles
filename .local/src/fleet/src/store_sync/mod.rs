//! store-sync's rules that read and write git objects, for the bash engine (`.local/bin/store-sync`), which calls
//! them through `agent-core store-sync` (its `rs`): the ask and hold merge drivers ([`merge_ask`], [`merge_hold`]), the lost-copy
//! last resort of every driver ([`keep_ours`]), the staging of a commit ([`stage`]), and the queue twins and requeues a merge settles ([`twins`]).
//!
//! The engine passes its state in the environment: STORE (the clone), SYNC_DIR (its `.sync`, where `sync.log`
//! and `lost/` live), HOST_TAG (the log's host) and STORE_NAME (`agent` or `notes`). Its lock fds are closed for this process (`rs`), so a git here holds none of them.

pub mod drivers;
pub mod feed;
pub mod merge_ask;
pub mod merge_hold;
pub mod merge_item;
pub mod merge_plan;
pub mod renumber;
pub mod settle;
pub mod stage;
pub mod twins;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One store-sync run's state.
pub struct Ctx {
    pub store: PathBuf,
    pub sync_dir: PathBuf,
    pub host: String,
    /// STORE_NAME: `agent` (the default) or `notes`.
    pub name: String,
}

impl Ctx {
    /// The engine's state from the environment; an error naming what is unset.
    pub fn from_env() -> Result<Ctx, String> {
        let need = |k: &str| {
            crate::env_set(k).ok_or_else(|| format!("{k} is not set (store-sync's rs passes it)"))
        };
        Ok(Ctx {
            store: need("STORE")?.into(),
            sync_dir: need("SYNC_DIR")?.into(),
            host: fleet_base::var("HOST_TAG"),
            name: crate::env_set("STORE_NAME").unwrap_or_else(|| "agent".into()),
        })
    }

    /// A git in the store. Plumbing only, which starts no auto maintenance, so the engine's NO_DETACHED_EXPIRE
    /// is not needed here.
    fn git(&self) -> Command {
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(&self.store)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    /// A git's stdout when it exits 0.
    fn run(&self, args: &[&str], index: Option<&Path>) -> Option<Vec<u8>> {
        let mut c = self.git();
        c.args(args);
        if let Some(i) = index {
            c.env("GIT_INDEX_FILE", i);
        }
        let o = fleet_base::output(&mut c).ok()?;
        o.status.success().then_some(o.stdout)
    }

    /// A git's stdout as text, less its last newline, when it exits 0.
    fn text(&self, args: &[&str], index: Option<&Path>) -> Option<String> {
        let out = self.run(args, index)?;
        let s = String::from_utf8_lossy(&out);
        Some(s.strip_suffix('\n').unwrap_or(&s).to_string())
    }

    /// The object `<rev>:<path>` exists.
    fn exists(&self, spec: &str) -> bool {
        self.run(&["cat-file", "-e", spec], None).is_some()
    }

    /// The blob at `<rev>:<path>`.
    fn cat(&self, spec: &str) -> Option<Vec<u8>> {
        self.run(&["cat-file", "-p", spec], None)
    }

    /// Every file path under `path` in `rev`, in git's order.
    fn paths(&self, rev: &str, path: &str) -> Vec<String> {
        let out = self
            .run(
                &["ls-tree", "-r", "-z", "--name-only", rev, "--", path],
                None,
            )
            .unwrap_or_default();
        out.split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect()
    }

    /// A temp path inside the clone's git dir, removed when dropped: a name only (`mk_dir` false, for an index
    /// read-tree writes), or a fresh directory.
    fn scratch(&self, mk_dir: bool) -> Option<Scratch> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = self.text(&["rev-parse", "--absolute-git-dir"], None)?;
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = PathBuf::from(dir).join(format!("store-sync-rs.{}.{n}", std::process::id()));
        if mk_dir {
            std::fs::create_dir(&p).ok()?;
        }
        Some(Scratch(p))
    }

    /// A line in sync.log as the engine's `log` writes it (`[date] [host] msg`); `loud` also prints it on
    /// stderr, as the engine prints a line that is not QUIET (stdout is this verb's answer). The engine's next
    /// line rotates the log.
    pub fn log(&self, loud: bool, msg: &str) {
        let at = fleet_base::clock::local_is(fleet_base::clock::now());
        let at = at.get(..19).unwrap_or(&at).replacen('T', " ", 1);
        let _ = std::fs::create_dir_all(&self.sync_dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.sync_dir.join("sync.log"))
        {
            let _ = writeln!(f, "[{at}] [{}] {msg}", self.host);
        }
        if loud {
            eprintln!("{msg}");
        }
    }
}

/// A temp path removed on drop, file or directory.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `git hash-object` of a file in the working directory (a driver's temp file), as git would store it.
fn hash_file(f: &Path) -> Option<String> {
    let mut c = Command::new("git");
    c.arg("hash-object")
        .arg("--")
        .arg(f)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let o = fleet_base::output(&mut c).ok()?;
    let h = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !h.is_empty()).then_some(h)
}

/// `git merge-file -q -p <ours> <base> <theirs>`: the merged text when it merges clean.
fn merge_file(base: &Path, ours: &Path, theirs: &Path) -> Option<Vec<u8>> {
    let (rc, out) = merge_file_rc(&[], base, ours, theirs)?;
    (rc == 0).then_some(out)
}

/// `git merge-file -q -p [extra] <ours> <base> <theirs>`: its exit code (255 for a signal) and stdout; None when
/// git cannot start.
fn merge_file_rc(
    extra: &[&str],
    base: &Path,
    ours: &Path,
    theirs: &Path,
) -> Option<(i32, Vec<u8>)> {
    let mut c = Command::new("git");
    c.args(["merge-file", "-q", "-p"])
        .args(extra)
        .arg(ours)
        .arg(base)
        .arg(theirs)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let o = fleet_base::output(&mut c).ok()?;
    Some((o.status.code().unwrap_or(255), o.stdout))
}

/// The value of the first `<key>: ` line of a file, as `sed -n '/^key: /{s///p;q;}'` reads it; empty when
/// there is none.
fn field(text: &str, key: &str) -> String {
    let pre = format!("{key}: ");
    text.split('\n')
        .find_map(|l| l.strip_prefix(pre.as_str()))
        .unwrap_or("")
        .to_string()
}

/// A file's text, empty when it cannot be read (a driver's missing base).
fn read(f: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(f).unwrap_or_default()).into_owned()
}

/// Lines as awk prints them: each ends in a newline, a last one without included.
fn lines_of(lines: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for l in lines {
        out.extend_from_slice(l.as_bytes());
        out.push(b'\n');
    }
    out
}

/// The last resort of merge-item and merge-ask: this side stands, whole or, with `keys`, for those alone, and the
/// remote copy is kept as `$SYNC_DIR/lost/<path, / as __>.lost-<its blob hash>`, named by content, so a merge
/// retried, or the in-memory merge-tree run before the real merge, finds it and logs nothing more; store-sync-age
/// reads any file there as red until someone settles it (re-applies what the remote side should have kept, with
/// agent-queue set) and deletes it. Exit 1, the conflict as before, only when the file cannot be written. Logged,
/// never printed: a driver's stdout is git's. Why: one item set two ways stopped every sync of the store until a
/// human resolved it, with no record of which side lost (35 minutes on 2026-11-21, ar-3439, ar-4471).
pub fn keep_ours(ctx: &Ctx, theirs: &Path, path: &str, keys: &str) -> i32 {
    let Some(h) = hash_file(theirs) else { return 1 };
    let lost = ctx.sync_dir.join("lost").join(format!(
        "{}.lost-{}",
        path.replace('/', "__"),
        h.get(..12).unwrap_or(&h)
    ));
    if lost.exists() {
        return 0;
    }
    let made = lost
        .parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
        && std::fs::copy(theirs, &lost).is_ok();
    if !made {
        return 1;
    }
    let shown = lost.to_string_lossy().into_owned();
    let home = fleet_base::var("HOME");
    let shown = match shown.strip_prefix(home.as_str()) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => shown,
    };
    let (alone, of) = if keys.is_empty() {
        (String::new(), "")
    } else {
        (format!(", in{keys} alone"), " of that")
    };
    ctx.log(
        false,
        &format!("merge-item: {path} differs on both sides past what merges{alone}; kept this side's copy{of}, the other is in {shown}"),
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_is_the_first_key_line_and_empty_when_absent() {
        let t = "resource: promote\nroster: \nby: a\nby: b\n";
        assert_eq!(field(t, "by"), "a");
        assert_eq!(field(t, "roster"), "");
        assert_eq!(field(t, "until"), "");
    }

    #[test]
    fn lines_end_each_in_a_newline() {
        assert_eq!(lines_of(&["a", "b"]), b"a\nb\n");
        assert_eq!(lines_of(&[]), b"");
    }
}
