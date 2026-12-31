//! store-sync: one engine keeps a machine's clone of a store and the shared remote one in step (`cli`, the
//! `store-sync` binary; usage.txt says what each verb does). The sync itself: `sync` (commit, merge origin,
//! push, then a snapshot to backup by `backup`), with its locks in `turn`, the clone's setup and repair in
//! `setup`, the merge in `merge`; `join` and `fresh` are their verbs, [`remote`] how a remote is reached.
//! The rules that read and write git objects run in the same process: the merge drivers git calls back through
//! this binary ([`drivers`]), the lost-copy last resort of every driver ([`keep_ours`]), the settles of a
//! conflicted merge ([`settle`]), the queue twins and requeues a merge settles ([`twins`]), the pull feed
//! ([`feed`]) and the renumber follow ([`renumber`]).

mod backup;
mod cli;
pub mod drivers;
mod engine;
pub mod feed;
mod fresh;
mod git_lock;
mod join;
mod merge;
pub mod merge_ask;
pub mod merge_hold;
pub mod merge_item;
pub mod merge_plan;
pub mod remote;
pub mod renumber;
pub mod settle;
mod setup;
mod sync;
mod turn;
pub mod twins;

pub use cli::run;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One store-sync run's state.
#[derive(Default)]
pub struct Ctx {
    pub store: PathBuf,
    pub sync_dir: PathBuf,
    pub host: String,
    /// STORE_NAME: `agent` (the default) or `notes`.
    pub name: String,
}

impl Ctx {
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

    /// A line in sync.log (`[date] [host] msg`), then the log rotated; `loud` also prints it on stderr unless the
    /// run is quiet (a driver's stdout is git's).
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
        rotate(&self.sync_dir.join("sync.log"));
        if loud && !quiet() {
            eprintln!("{msg}");
        }
    }
}

/// How big sync.log grows before [`rotate`] cuts it to its last [`LOG_KEEP`] lines.
const LOG_MAX: u64 = 1_048_576; // limit(size): a log file's size cap, no operator choice
const LOG_KEEP: usize = 1000; // mechanism: the lines a cut keeps, with the cap above

/// Cut a log past LOG_MAX to its last LOG_KEEP lines, NULs dropped. The newest COMPLETE line survives the cut,
/// since store-sync-age reads it: on 2026-11-18 a flood of commit errors rotated it out, and the stale store
/// read as unreadable instead of stale. A NUL run from an unclean shutdown made grep read it as binary.
fn rotate(log: &Path) {
    if std::fs::metadata(log).map_or(true, |m| m.len() <= LOG_MAX) {
        return;
    }
    let Ok(raw) = std::fs::read(log) else { return };
    let _ = agent_core::files::replace(log, cut(&String::from_utf8_lossy(&raw).replace('\0', "")));
}

/// [`rotate`]'s text: the last LOG_KEEP lines, after the newest COMPLETE line when they lack it.
fn cut(text: &str) -> String {
    let lines: Vec<&str> = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect();
    let complete = |l: &str| {
        l.strip_prefix('[')
            .and_then(|r| r.split_once("] ["))
            .and_then(|(_, r)| r.split_once("] "))
            .is_some_and(|(h, m)| !h.contains(']') && m.starts_with("COMPLETE:"))
    };
    let last = lines.iter().rev().find(|l| complete(l));
    let keep = &lines[lines.len().saturating_sub(LOG_KEEP)..];
    let mut out = String::new();
    if let Some(l) = last.filter(|l| !keep.contains(l)) {
        out.push_str(l);
        out.push('\n');
    }
    for l in keep {
        out.push_str(l);
        out.push('\n');
    }
    out
}

static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The run prints no log line (`--bg`, a whole-store fresh): bash's QUIET.
pub(crate) fn quiet() -> bool {
    QUIET.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn set_quiet(on: bool) {
    QUIET.store(on, std::sync::atomic::Ordering::Relaxed);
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
    fn a_cut_keeps_the_tail_and_the_newest_complete_line() {
        let mut t = String::from("[d] [h] COMPLETE: old\n[d] [h] COMPLETE: new\n");
        for i in 0..LOG_KEEP {
            t.push_str(&format!("[d] [h] ERROR: {i}\n"));
        }
        let c = cut(&t);
        assert!(c.starts_with("[d] [h] COMPLETE: new\n[d] [h] ERROR: 0\n"));
        assert_eq!(c.lines().count(), LOG_KEEP + 1);
        assert_eq!(cut("[d] [h] COMPLETE: a\nb\n"), "[d] [h] COMPLETE: a\nb\n");
    }

    #[test]
    fn lines_end_each_in_a_newline() {
        assert_eq!(lines_of(&["a", "b"]), b"a\nb\n");
        assert_eq!(lines_of(&[]), b"");
    }
}
