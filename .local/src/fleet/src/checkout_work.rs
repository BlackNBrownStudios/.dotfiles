//! A checkout's work that has not landed: the files its branch holds ahead of a base whose content
//! the base has not kept (`ahead_paths`, `unlanded`), and the dirty files that are the session's own
//! (`dirty_paths`). One home for the rule: fleet-sessions reads it in process (sessions/gitfacts.rs,
//! handed.rs, held.rs), and a fleet worker's panel (`wp_git` in `.local/lib/fleet-worker-panel.sh`)
//! asks `agent-core checkout` (core_cli/checkout.rs), the binary every worker builds.

use agent_core::cmd::stdout_of;
use fleet_store::queue::planscan::realpath_m;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The all-zero entry a tree that lacks a path reads as, which git log --raw gives a deletion.
const ABSENT: &str = "000000 0000000000000000000000000000000000000000";

/// The diff patch_landed and patch_at take: no context, binary in full, no renames, no user diff
/// driver or color.
const DIFF0: [&str; 6] = [
    "-U0",
    "--binary",
    "--no-renames",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
];

/// A status read that stays serial: recursive status across many worktrees multiplies index reader
/// and preload threads, and a read takes no optional index.lock (a pass killed mid-scan would leave
/// one and fail the repo's next commit). The repo config is not changed and no submodule dirt hidden.
const SERIAL: [&str; 5] = [
    "--no-optional-locks",
    "-c",
    "index.threads=1",
    "-c",
    "core.preloadIndex=false",
];

/// git run in `dir`, as `git -C <dir>`.
pub(crate) fn git(dir: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    c
}

/// git in `dir` with literal pathspecs, so an odd name matches as git printed it.
fn lgit(dir: &str) -> Command {
    let mut c = git(dir);
    c.arg("--literal-pathspecs");
    c
}

/// `args`' stdout, its trailing newline cut; None when git failed.
fn out(dir: &str, args: &[&str]) -> Option<String> {
    stdout_of(git(dir).args(args))
}

/// `$(git ...)`: the stdout, empty when git failed.
fn text(dir: &str, args: &[&str]) -> String {
    out(dir, args).unwrap_or_default()
}

thread_local! {
    /// A read in this thread's walk failed: a git that did not start, died, or exited non-zero
    /// where it cannot by design, or a scratch file not written. `ahead_at` keeps no answer that
    /// met one. A git that exits non-zero for an absent path (`rev-parse --verify`, `cat-file`)
    /// reads as absent, as before.
    static READ_FAILED: Cell<bool> = const { Cell::new(false) };
}

fn read_failed() {
    READ_FAILED.with(|f| f.set(true));
}

/// `c` exited 0; a command that did not start is also a failed read.
fn ok(mut c: Command) -> bool {
    let s = fleet_base::status(
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    s.inspect_err(|_| read_failed()).is_ok_and(|s| s.success())
}

/// `a` is an ancestor of `b` in `dir`, with no lazy fetch of a missing commit.
fn is_ancestor(dir: &str, a: &str, b: &str) -> bool {
    let mut c = git(dir);
    c.env("GIT_NO_LAZY_FETCH", "1")
        .args(["merge-base", "--is-ancestor", a, b]);
    ok(c)
}

/// A command's raw stdout (a pipe's left side); a non-zero exit is a failed read.
fn bytes(c: &mut Command) -> Vec<u8> {
    match fleet_base::output(c.stdin(Stdio::null()).stderr(Stdio::null())) {
        Ok(o) if o.status.success() => o.stdout,
        Ok(o) => {
            read_failed();
            o.stdout
        }
        Err(_) => {
            read_failed();
            Vec::new()
        }
    }
}

/// `input | git -C dir patch-id --stable`: "<patch id> <commit>" lines.
fn patch_ids(dir: &str, input: Vec<u8>) -> String {
    let mut c = git(dir);
    c.args(["patch-id", "--stable"]);
    String::from_utf8_lossy(&fed(c, input)).into_owned()
}

/// `input | c`: its raw stdout, whatever its exit; nothing for no input.
fn fed(mut c: Command, input: Vec<u8>) -> Vec<u8> {
    if input.is_empty() {
        return Vec::new();
    }
    let Ok(mut child) = fleet_base::spawn(
        c.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    ) else {
        read_failed();
        return Vec::new();
    };
    // Written on its own thread: git answers as it reads, so a long input would fill both pipes.
    let feeder = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        })
    });
    let mut got = Vec::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_end(&mut got);
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        read_failed();
    }
    if let Some(f) = feeder {
        let _ = f.join();
    }
    got
}

/// The first patch id of a diff, empty for none.
fn patch_id(dir: &str, diff: Vec<u8>) -> String {
    patch_ids(dir, diff)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

fn lines(s: &str) -> impl Iterator<Item = &str> {
    s.lines().filter(|l| !l.is_empty())
}

/// The files `dir`'s branch changed since the merge base whose content in HEAD `base` has not had,
/// one repo-relative path each, sorted. A squash-merged branch, or a local merge commit whose content
/// is already on the base, changed files the base now has, so they do not count. A branch that merged
/// the base while the base merged it has two merge bases (a criss-cross); a file the branch only took
/// in from the base differs from one of them, so it must differ from all. A file the base took and then
/// changed again is landed too (`not_landed`), as is a submodule pin the base has moved past (ar-89: ucp
/// agent-2 and agent-57 read STALLED after squash #1521 and #1580). None when HEAD and `base` share
/// no history.
pub fn ahead_paths(dir: &str, base: &str) -> Vec<String> {
    ahead_paths_kept(&kept_dir(), dir, base)
}

/// mechanism: how long a kept `ahead_paths` answer is reused. The answer is a function of the two
/// commits alone, so this only bounds a wrong one kept from a read git failed part way (those lean to
/// "not landed"), and lets the dir be purged.
const KEEP: Duration = Duration::from_secs(3600);

/// Where `ahead_paths` keeps its answers, one file per HEAD and base commit pair.
fn kept_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| agent_core::session::home().join(".cache"), PathBuf::from)
        .join("fleet/ahead-paths")
}

/// `ahead_paths`, its answer kept in `kept` by the commits HEAD and `base` resolve to. The answer is
/// read from those two commits' history alone, which their ids fix, so it is reused until either moves
/// (or KEEP passes). fleet-sessions read it for every session every minute: the patch-id walk behind it
/// was over half of the tick's git CPU on the lease holder while neither commit had moved (hc-2466).
/// An answer that read a submodule's checkout or met a failed read is not kept.
fn ahead_paths_kept(kept: &Path, dir: &str, base: &str) -> Vec<String> {
    let Some((head, tip)) = commits(dir, base) else {
        return ahead_at(dir, "HEAD", base).0;
    };
    let file = kept.join(format!("{head}-{tip}"));
    if let Some(text) = fresh(&file) {
        return lines(&text).map(str::to_string).collect();
    }
    let (paths, keep) = ahead_at(dir, &head, &tip);
    if keep {
        let _ = keep_answer(kept, &file, &paths.join("\n"));
    }
    paths
}

/// The commit ids HEAD and `base` name in `dir`, read in one call; None unless both resolve.
fn commits(dir: &str, base: &str) -> Option<(String, String)> {
    let got = out(
        dir,
        &["rev-parse", "HEAD^{commit}", &format!("{base}^{{commit}}")],
    )?;
    let mut ids = got
        .lines()
        .filter(|l| l.len() >= 40 && l.bytes().all(|b| b.is_ascii_hexdigit()));
    match (ids.next(), ids.next(), ids.next()) {
        (Some(h), Some(b), None) => Some((h.to_string(), b.to_string())),
        _ => None,
    }
}

/// The kept answer in `file`, when it is younger than KEEP.
fn fresh(file: &Path) -> Option<String> {
    let age = std::fs::metadata(file)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()?;
    (age < KEEP)
        .then(|| std::fs::read_to_string(file).ok())
        .flatten()
}

/// `text` kept as `file` in `kept`, renamed into place whole so a reader never sees half of it. Once a
/// KEEP, the answers older than KEEP go first, so the dir holds about one KEEP of HEAD and base moves.
fn keep_answer(kept: &Path, file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(kept)?;
    let mark = kept.join(".purged");
    if fresh(&mark).is_none() {
        std::fs::write(&mark, "")?;
        for e in std::fs::read_dir(kept)?.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= KEEP);
            if old && e.file_name() != ".purged" {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    agent_core::files::replace(file, text)
}

/// A number no other call in this process returns.
fn unique() -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// `ahead_paths` of `head` against `base`, and whether the answer may be kept: false when a read
/// failed or a submodule's checkout was read, since either can answer otherwise for the same commits.
fn ahead_at(dir: &str, head: &str, base: &str) -> (Vec<String>, bool) {
    READ_FAILED.with(|f| f.set(false));
    let Some(mbs) = out(dir, &["merge-base", "--all", base, head]) else {
        return (Vec::new(), false);
    };
    let mbs: Vec<&str> = lines(&mbs).collect();
    if mbs.is_empty() {
        return (Vec::new(), false);
    }
    let names = |from: &str| -> Option<BTreeSet<String>> {
        Some(
            lines(&out(dir, &["diff", "--name-only", from, head])?)
                .map(str::to_string)
                .collect(),
        )
    };
    let Some(mut changed) = names(base) else {
        return (Vec::new(), false);
    };
    for mb in &mbs {
        if changed.is_empty() {
            break;
        }
        let Some(since) = names(mb) else {
            return (changed.into_iter().collect(), false);
        };
        changed.retain(|p| since.contains(p));
    }
    if changed.is_empty() {
        return (Vec::new(), true);
    }
    let ps: Vec<String> = changed.into_iter().collect();
    let Some(top) = out(dir, &["rev-parse", "--show-toplevel"]) else {
        return (ps, false);
    };
    // A pin is read in the submodule's checkout, which a later pass may find otherwise.
    let pins = tree_entries(&top, head, &ps)
        .values()
        .any(|e| e.starts_with("160000 "));
    let left = not_landed(&top, head, base, &mbs, ps);
    (left, !pins && !READ_FAILED.with(Cell::get))
}

/// `(mode, sha)` of each of `ps` in the tree of `rev`, by path.
fn tree_entries(top: &str, rev: &str, ps: &[String]) -> HashMap<String, String> {
    let mut c = lgit(top);
    c.args(["ls-tree", "-r", rev, "--"]).args(ps);
    let got = bytes(&mut c);
    String::from_utf8_lossy(&got)
        .lines()
        .filter_map(|l| {
            let (meta, path) = l.split_once('\t')?;
            let f: Vec<&str> = meta.split(' ').collect();
            Some((path.to_string(), format!("{} {}", f.first()?, f.get(2)?)))
        })
        .collect()
}

fn sha(entry: Option<&String>) -> &str {
    entry
        .map_or(ABSENT, String::as_str)
        .split(' ')
        .nth(1)
        .unwrap_or_default()
}

/// The paths of `ps` whose HEAD content `base` has not kept, in `ps`' order. A path is landed when the
/// base tip differs from every merge base there (a base that reverted the path holds none of the
/// branch's work) and one of these holds:
///   - a base commit the branch lacks (HEAD..base, a merge by its first-parent diff) gave it HEAD's
///     mode and blob or pin, so a squash the base then moved past counts 0;
///   - a submodule pin: HEAD moved it forward from every merge base's to a commit the base's pin
///     descends from (checked only where the submodule is checked out);
///   - a file: a base commit carries the branch's change to it, at the same place (`patch_landed`).
///
/// Only the paths that differ from the base tip and every merge base get here, so the walk is
/// bounded by them. A path git quotes (core.quotePath) matches no pathspec and still counts, as diff
/// --name-only named it.
fn not_landed(top: &str, head: &str, base: &str, mbs: &[&str], ps: Vec<String>) -> Vec<String> {
    let mut log = lgit(top);
    log.args([
        "log",
        "--no-renames",
        "--diff-merges=first-parent",
        "--format=",
        "--raw",
        "--no-abbrev",
        &format!("{head}..{base}"),
        "--",
    ])
    .args(&ps);
    // "<path>\t<mode> <sha>" each base commit gave a path.
    let log = bytes(&mut log);
    let seen: HashSet<String> = String::from_utf8_lossy(&log)
        .lines()
        .filter(|l| l.starts_with(':'))
        .filter_map(|l| {
            let (meta, path) = l.split_once('\t')?;
            let f: Vec<&str> = meta.split(' ').collect();
            Some(format!("{path}\t{} {}", f.get(1)?, f.get(3)?))
        })
        .collect();
    let at_head = tree_entries(top, head, &ps);
    let tip = tree_entries(top, base, &ps);
    let mut reverted: HashSet<&str> = HashSet::new();
    for mb in mbs {
        let at = tree_entries(top, mb, &ps);
        for p in &ps {
            if sha(tip.get(p)) == sha(at.get(p)) {
                reverted.insert(p);
            }
        }
    }
    let mut left = Vec::new();
    for p in &ps {
        let h = at_head.get(p);
        let back = reverted.contains(p.as_str());
        if !back && seen.contains(&format!("{p}\t{}", h.map_or(ABSENT, String::as_str))) {
            continue;
        }
        let pin = h.is_some_and(|e| e.starts_with("160000 "));
        if !back && pin && pin_moved_past(top, base, mbs, p, sha(h)) {
            continue;
        }
        if !back && !pin && patch_landed(top, head, base, mbs, p) {
            continue;
        }
        left.push(p.clone());
    }
    left
}

/// HEAD's pin `pin` of the submodule `p` is one the base's pin descends from, moved forward from every
/// merge base's: a pin moved back to an older commit is the branch's change, though the base
/// descends from it. Read only where the submodule is checked out.
fn pin_moved_past(top: &str, base: &str, mbs: &[&str], p: &str, pin: &str) -> bool {
    let sub = format!("{top}/{p}");
    if !Path::new(&sub).join(".git").exists() {
        return false;
    }
    let Some(bpin) = out(
        top,
        &["rev-parse", "-q", "--verify", &format!("{base}:{p}")],
    ) else {
        return false;
    };
    if !is_ancestor(&sub, pin, &bpin) {
        return false;
    }
    !mbs.iter().any(|mb| {
        let at = text(top, &["rev-parse", "-q", "--verify", &format!("{mb}:{p}")]);
        is_ancestor(&sub, pin, &at)
    })
}

/// A first-parent commit in HEAD..`base` carries the branch's own change to `p` (its diff from a
/// merge base) and no newer one there carries it reversed. A squash whose base had changed the file
/// since the branch point gave it no blob HEAD has (2026-11-28 agent-7 and agent-16: #3887 moved
/// .local/bin/fleet-bench before squash #3895, ar-7881). Diffs have no context (-U0), so a base edit
/// next to the branch's hunk still matches; a -U0 patch-id ignores where a hunk sits, so each match
/// must also pass `patch_at`. The commit list is read whole before any decision.
fn patch_landed(top: &str, head: &str, base: &str, mbs: &[&str], p: &str) -> bool {
    let mut log = lgit(top);
    log.args(["log", "-p"]).args(DIFF0).args([
        "--first-parent",
        "--topo-order",
        "--diff-merges=first-parent",
        "--format=commit %H",
        &format!("{head}..{base}"),
        "--",
        p,
    ]);
    let ids = patch_ids(top, bytes(&mut log));
    if ids.trim().is_empty() {
        return false;
    }
    let diff = |from: &str, to: &str| {
        let mut c = lgit(top);
        c.arg("diff").args(DIFF0).args([from, to, "--", p]);
        bytes(&mut c)
    };
    for mb in mbs {
        let fwd = patch_id(top, diff(mb, head));
        if fwd.is_empty() {
            continue;
        }
        let rev = patch_id(top, diff(head, mb));
        // Newest first: a reversal met before a match means the base took the change back out.
        for l in lines(&ids) {
            let (id, c) = l.split_once(' ').unwrap_or((l, ""));
            if id == rev {
                break;
            }
            if id == fwd && patch_at(top, head, c, mb, p) {
                return true;
            }
        }
    }
    false
}

/// The mode of `p` in `rev`'s tree, empty when it has none.
fn mode_at(top: &str, rev: &str, p: &str) -> String {
    let mut c = lgit(top);
    c.args(["ls-tree", rev, "--", p]);
    let got = bytes(&mut c);
    String::from_utf8_lossy(&got)
        .split(' ')
        .next()
        .unwrap_or_default()
        .trim_end_matches('\n')
        .to_string()
}

/// git with no repo and no user or system config (apply.whitespace, autocrlf) around it.
fn isolated(cwd: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    c
}

/// The blob `top` hashes `file` to (the repo's own hash, so a sha256 repo compares like for like).
fn hash_of(top: &str, file: &Path) -> String {
    let mut c = git(top);
    c.args(["hash-object", "--no-filters", "--"]).arg(file);
    stdout_of(&mut c).unwrap_or_else(|| {
        read_failed();
        String::new()
    })
}

/// The branch's change to `p` (merge base `mb` to HEAD), put on `c`'s first parent, gives exactly
/// `c`'s `p`, and `c` has HEAD's mode there when the branch changed it. A base commit that made the
/// same text change on another line fails, as that line on the base still holds the old text. Two
/// ways to put it, either one enough: a 3-way merge-file, which places a pure insertion the base has
/// shifted, and the -U0 patch through git apply, which takes an edit next to one the base made
/// (merge-file conflicts). Both run outside any repo and any config, in a scratch dir.
fn patch_at(top: &str, head: &str, c: &str, mb: &str, p: &str) -> bool {
    let m_head = mode_at(top, head, p);
    if mode_at(top, mb, p) != m_head && mode_at(top, c, p) != m_head {
        return false;
    }
    let want = text(top, &["rev-parse", "-q", "--verify", &format!("{c}:{p}")]);
    let Ok(d) = scratch_dir() else {
        read_failed();
        return false;
    };
    let landed = patch_at_in(top, head, c, mb, p, &want, &d);
    let _ = std::fs::remove_dir_all(&d);
    landed
}

fn patch_at_in(top: &str, head: &str, c: &str, mb: &str, p: &str, want: &str, d: &Path) -> bool {
    let t = d.join("t");
    let target = t.join(p);
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let blob = |rev: &str| out_bytes(top, &["cat-file", "blob", &format!("{rev}:{p}")]);
    // A side that lacks the path is an empty file to merge-file; to git apply the parent's file is
    // simply absent.
    let parent = blob(&format!("{c}^"));
    if let Some(b) = &parent {
        agent_core::files::report_write(&target, std::fs::write(&target, b));
    }
    let (fp, fm, fh) = (d.join("parent"), d.join("mb"), d.join("head"));
    let wrote = [
        (&fp, parent.unwrap_or_default()),
        (&fm, blob(mb).unwrap_or_default()),
        (&fh, blob(head).unwrap_or_default()),
    ]
    .iter()
    .all(|(f, b)| std::fs::write(f, b).is_ok());
    if !wrote {
        read_failed();
        return false;
    }
    if !want.is_empty() && merged_to(top, d, [&fp, &fm, &fh], want) {
        return true;
    }
    applied_to(top, head, mb, p, want, d)
}

/// The 3-way merge-file of the parent, merge base and HEAD sides in `d` hashes to `want`.
fn merged_to(top: &str, d: &Path, sides: [&PathBuf; 3], want: &str) -> bool {
    let mut m = isolated(d);
    m.args(["merge-file", "-p"]).args(sides);
    let Ok(o) = fleet_base::output(m.stdin(Stdio::null()).stderr(Stdio::null())) else {
        read_failed();
        return false;
    };
    let merged = d.join("merged");
    o.status.success()
        && std::fs::write(&merged, &o.stdout).is_ok()
        && hash_of(top, &merged) == want
}

/// The branch's -U0 patch to `p`, applied by git apply to the parent's file under `d`/t, gives `want`
/// (empty: the file is gone).
fn applied_to(top: &str, head: &str, mb: &str, p: &str, want: &str, d: &Path) -> bool {
    let (t, target) = (d.join("t"), d.join("t").join(p));
    let mut diff = lgit(top);
    diff.arg("diff").args(DIFF0).args([mb, head, "--", p]);
    let patch = bytes(&mut diff);
    if std::fs::write(d.join("patch"), &patch).is_err() {
        read_failed();
        return false;
    }
    let mut apply = isolated(&t);
    apply.env("GIT_CEILING_DIRECTORIES", d).args([
        "apply",
        "--unidiff-zero",
        "--whitespace=nowarn",
        "../patch",
    ]);
    if !ok(apply) {
        return false;
    }
    let got = if target.is_file() {
        hash_of(top, &target)
    } else {
        String::new()
    };
    got == want
}

fn out_bytes(dir: &str, args: &[&str]) -> Option<Vec<u8>> {
    let o = fleet_base::output(
        git(dir)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    o.status.success().then_some(o.stdout)
}

/// A private empty dir under the temp dir.
fn scratch_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let mut b = std::fs::DirBuilder::new();
    b.mode(0o700);
    loop {
        let n = unique();
        let d = std::env::temp_dir().join(format!("checkout-work.{}.{n}", std::process::id()));
        match b.create(&d) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            r => return r.map(|()| d),
        }
    }
}

/// The commit the superproject's default branch pins for `dir` when `dir` is a submodule and this
/// clone has that commit. `base_of` names that branch for the superproject (a pass's fetch then
/// default base; a worker's `wp_base`). A submodule's own default branch says nothing about what
/// landed: the pin may sit on a pin-merge commit another session owns, off master by design
/// (2026-11-16 unity-core-playground-agent-20 read STALLED "3 file(s) not on the default branch"
/// with a clean tree and HEAD the pin on origin/main).
pub fn submodule_pin(dir: &str, base_of: impl FnOnce(&str) -> String) -> Option<String> {
    let sup = text(dir, &["rev-parse", "--show-superproject-working-tree"]);
    if sup.is_empty() {
        return None;
    }
    let top = text(dir, &["rev-parse", "--show-toplevel"]);
    let rel = top
        .strip_prefix(&format!("{sup}/"))
        .unwrap_or(&top)
        .to_string();
    let base = base_of(&sup);
    if base.is_empty() {
        return None;
    }
    let tree = text(&sup, &["ls-tree", &base, "--", &rel]);
    let pin = tree.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.get(1) == Some(&"commit")).then(|| f.get(2).map(|s| s.to_string()))?
    })?;
    let mut c = git(dir);
    c.env("GIT_NO_LAZY_FETCH", "1")
        .args(["cat-file", "-e", &format!("{pin}^{{commit}}")]);
    ok(c).then_some(pin)
}

/// How many files `dir` holds off `base`: `ahead_paths`' count, except that in a submodule work is
/// landed once it is on `base` or pinned by the superproject's default branch (`submodule_pin`, with
/// `base_of`): the files off both. The one count every reader of "not on the default branch" takes.
pub fn unlanded(dir: &str, base: &str, base_of: impl FnOnce(&str) -> String) -> usize {
    unlanded_of(dir, ahead_paths(dir, base).len(), base_of)
}

/// `unlanded` from the count `ahead` against the base, already read.
fn unlanded_of(dir: &str, ahead: usize, base_of: impl FnOnce(&str) -> String) -> usize {
    if ahead == 0 {
        return 0;
    }
    match submodule_pin(dir, base_of) {
        Some(pin) => ahead.min(ahead_paths(dir, &pin).len()),
        None => ahead,
    }
}

/// What a worker's panel row carries of one checkout: the unlanded count, the paths ahead of the base
/// (only up to `cap` of them, else none: a stale clone far behind its base would ship thousands per
/// row, and superseded_here reads an empty list as one that holds the branch) and the dirty paths.
pub struct Work {
    pub ahead: usize,
    pub ahead_paths: Vec<String>,
    pub dirty: Vec<String>,
}

pub fn work(
    dir: &str,
    base: &str,
    base_of: impl FnOnce(&str) -> String,
    edited: &str,
    foreign: bool,
    cap: usize,
) -> Work {
    let paths = ahead_paths(dir, base);
    let ahead = unlanded_of(dir, paths.len(), base_of);
    Work {
        ahead,
        ahead_paths: if ahead > 0 && ahead <= cap {
            paths
        } else {
            Vec::new()
        },
        dirty: dirty_paths(&worktrees(), dir, edited, foreign, base),
    }
}

/// Where session worktrees live: `$HOME/.worktrees`.
pub fn worktrees() -> String {
    format!("{}/.worktrees", agent_core::session::home().display())
}

/// The session's dirty files in `dir`, one repo-relative path each. In its own worktree (under
/// `worktrees`) every dirty file is its own. A repo's main checkout is shared with the human and
/// other sessions, so there only the files this session edited (`edited`, one absolute path a line)
/// count: the human's half-done config is not this session's to land. `foreign` marks a worktree the
/// session edited that is not its own cwd (edited_work_blockers): there a submodule pointer is
/// another writer's (`foreign_pin`). Status -z: no quoting of odd names; --no-renames: one record a
/// path. An untracked file `base`'s .gitignore files cover is not dirt (`base_unignored`).
pub fn dirty_paths(
    worktrees: &str,
    dir: &str,
    edited: &str,
    foreign: bool,
    base: &str,
) -> Vec<String> {
    let entries = |at: &str, extra: &[&str]| -> Vec<String> {
        let mut c = Command::new("git");
        c.args(SERIAL)
            .arg("-C")
            .arg(at)
            .args(["status", "--porcelain", "-z", "--no-renames"])
            .args(extra);
        let got = bytes(&mut c);
        let recs = got
            .split(|b| *b == 0)
            .filter(|e| e.len() > 3)
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect();
        base_unignored(dir, base, recs)
    };
    if !worktrees.is_empty() && format!("{dir}/").starts_with(&format!("{worktrees}/")) {
        return entries(dir, &[])
            .into_iter()
            .filter(|e| !submodule_noise(dir, e) && !(foreign && foreign_pin(dir, &e[3..], edited)))
            .map(|e| e[3..].to_string())
            .collect();
    }
    if edited.is_empty() {
        return Vec::new();
    }
    let Some(top) = out(dir, &["rev-parse", "--show-toplevel"]) else {
        return Vec::new();
    };
    let mine: HashSet<String> = lines(edited).map(realpath_m).collect();
    // -uall: an untracked file inside a new dir is listed by name, as edited_files names it.
    entries(dir, &["-uall"])
        .into_iter()
        .filter(|e| !submodule_noise(&top, e))
        .filter(|e| mine.contains(&format!("{top}/{}", &e[3..])))
        .map(|e| e[3..].to_string())
        .collect()
}

/// `recs` (status records) less each untracked one the .gitignore files on `base` cover. A branch cut
/// before the base ignored a path holds it untracked until it merges the base, and that is build
/// output, not dirt (ar-11625: dotfiles-agent-8 read STALLED on .local/src/target/, ignored on main
/// since #6691). check-ignore runs on a scratch tree holding only the base's .gitignore files, so
/// every level reads as the base has it; info/exclude and the user's still apply.
fn base_unignored(dir: &str, base: &str, recs: Vec<String>) -> Vec<String> {
    let untracked: Vec<&str> = recs.iter().filter_map(|e| e.strip_prefix("?? ")).collect();
    if base.is_empty() || untracked.is_empty() {
        return recs;
    }
    // A branch whose .gitignore files match the base's already reads its rules: no scratch tree a tick.
    let mut same = git(dir);
    same.args([
        "diff",
        "--quiet",
        "HEAD",
        base,
        "--",
        ":(glob)**/.gitignore",
    ]);
    if ok(same) {
        return recs;
    }
    let Some(gd) = out(dir, &["rev-parse", "--absolute-git-dir"]) else {
        return recs;
    };
    let Ok(t) = scratch_dir() else {
        return recs;
    };
    let listed = out_bytes(dir, &["ls-tree", "-r", "-z", "--name-only", base]).unwrap_or_default();
    for p in listed.split(|b| *b == 0).map(String::from_utf8_lossy) {
        if p != ".gitignore" && !p.ends_with("/.gitignore") {
            continue;
        }
        let at = t.join(&*p);
        let blob = out_bytes(dir, &["cat-file", "blob", &format!("{base}:{p}")]);
        if let (Some(parent), Some(blob)) = (at.parent(), blob) {
            let wrote = std::fs::create_dir_all(parent).and_then(|()| std::fs::write(&at, blob));
            agent_core::files::report_write(&at, wrote);
        }
    }
    let mut check = Command::new("git");
    check
        .arg(format!("--git-dir={gd}"))
        .arg(format!("--work-tree={}", t.display()))
        .args(["check-ignore", "--no-index", "-z", "--stdin"]);
    let input: Vec<u8> = untracked
        .iter()
        .flat_map(|p| [p.as_bytes(), b"\0"].concat())
        .collect();
    let got = fed(check, input);
    let _ = std::fs::remove_dir_all(&t);
    let gone: HashSet<&[u8]> = got.split(|b| *b == 0).filter(|p| !p.is_empty()).collect();
    recs.into_iter()
        .filter(|e| {
            !e.strip_prefix("?? ")
                .is_some_and(|p| gone.contains(p.as_bytes()))
        })
        .collect()
}

/// A submodule entry (a status record) that is not the session's work, by `empty_submodule` or
/// `moved_pin`. Never a plain file.
fn submodule_noise(dir: &str, e: &str) -> bool {
    let path = &e[3..];
    empty_submodule(dir, path) || (e.starts_with(" M") && moved_pin(dir, path))
}

/// The submodule at `sub` has no commit no remote ref holds and a clean tree (any working or
/// untracked file inside it is work).
fn pushed_and_clean(sub: &str) -> bool {
    if !text(sub, &["rev-list", "-1", "HEAD", "--not", "--remotes"]).is_empty() {
        return false;
    }
    let mut c = Command::new("git");
    c.args(SERIAL)
        .arg("-C")
        .arg(sub)
        .args(["status", "--porcelain", "--ignore-submodules=none"]);
    stdout_of(&mut c).unwrap_or_default().is_empty()
}

/// A submodule pointer in a worktree the session edited but does not sit in, with no edited path at
/// or inside that submodule. The session that owns that tree, or a canary cut at an old commit, moved
/// or staged the pin (a staged pin moved_pin keeps), so it is not this session's to land (ar-5937).
/// Only a bare pointer: a working or untracked file inside the submodule, or a commit there no remote
/// ref holds, is work a Bash edit (not in edited_files) may have made, so it stays dirt.
fn foreign_pin(dir: &str, path: &str, edited: &str) -> bool {
    if !Path::new(dir).join(path).join(".git").exists() {
        return false;
    }
    let mut c = lgit(dir);
    c.args(["ls-files", "-s", "-z", "--", path]);
    let staged = bytes(&mut c);
    if !staged.starts_with(b"160000 ") {
        return false;
    }
    let sub = realpath_m(&format!("{dir}/{path}"));
    let inside = format!("{sub}/");
    if lines(edited)
        .map(realpath_m)
        .any(|f| f == sub || f.starts_with(&inside))
    {
        return false;
    }
    pushed_and_clean(&format!("{dir}/{path}"))
}

/// A submodule whose checkout sits at another commit than the index pin (` M`, nothing staged) with
/// its own tree clean. A canary worktree cut at an old commit reads it for the pointers the stow and
/// the shared clones moved on (.local/src/android-suite, gungan: ar-4016, razer dotfiles-agent-17 and
/// -18 read STALLED). A staged pin, a commit no remote ref holds, or any working or untracked file
/// inside the submodule is still the session's work.
fn moved_pin(dir: &str, path: &str) -> bool {
    let Some(entry) = out(dir, &["ls-tree", "HEAD", "--", path]) else {
        return false;
    };
    entry.starts_with("160000 ")
        && Path::new(dir).join(path).join(".git").exists()
        && pushed_and_clean(&format!("{dir}/{path}"))
}

/// A submodule cloned with --no-checkout has HEAD but no index entries or working files, so status
/// reports every file as a staged deletion though nothing was touched (ar-1057: finished sessions
/// read STALLED). Only at the unchanged pin; a populated index, a working file or a staged or
/// content-dirty moved pin is still dirt (an unstaged clean one is moved_pin's).
fn empty_submodule(dir: &str, path: &str) -> bool {
    let sub = format!("{dir}/{path}");
    if !Path::new(&sub).join(".git").exists() {
        return false;
    }
    let (Some(pin), Some(staged), Some(head)) = (
        out(dir, &["rev-parse", &format!("HEAD:{path}")]),
        out(dir, &["rev-parse", &format!(":{path}")]),
        out(&sub, &["rev-parse", "HEAD"]),
    ) else {
        return false;
    };
    if pin != head || staged != head {
        return false;
    }
    // No index file at all: a `git rm -r .` leaves an empty one, and that deletion is real dirt.
    let Some(gitdir) = out(&sub, &["rev-parse", "--absolute-git-dir"]) else {
        return false;
    };
    if Path::new(&gitdir).join("index").exists() || holds_a_file(Path::new(&sub)) != Some(false) {
        return false;
    }
    out(&sub, &["ls-files"]).is_some_and(|f| f.is_empty())
}

/// Whether `dir` holds anything but directories below it, `.git` entries not read; None when a
/// directory could not be read.
fn holds_a_file(dir: &Path) -> Option<bool> {
    for e in std::fs::read_dir(dir).ok()? {
        let e = e.ok()?;
        if e.file_name() == ".git" {
            continue;
        }
        if !e.file_type().ok()?.is_dir() {
            return Some(true);
        }
        if holds_a_file(&e.path())? {
            return Some(true);
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git;
    use fleet_base::test_util::Scratch;
    use std::time::SystemTime;

    /// A repo at `<s>/wt` on branch `feat` one commit ahead of `main` with `a`, while `main` moved on
    /// with `b`: `a` is the branch's unlanded work.
    fn branch_ahead(s: &Scratch) -> PathBuf {
        let wt = s.0.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        git(&wt, &["init", "-q", "-b", "main"]);
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&wt, &["checkout", "-q", "-b", "feat"]);
        std::fs::write(wt.join("a"), "a\n").unwrap();
        git(&wt, &["add", "a"]);
        git(&wt, &["commit", "-q", "-m", "a"]);
        git(&wt, &["checkout", "-q", "main"]);
        std::fs::write(wt.join("b"), "b\n").unwrap();
        git(&wt, &["add", "b"]);
        git(&wt, &["commit", "-q", "-m", "b"]);
        git(&wt, &["checkout", "-q", "feat"]);
        wt
    }

    fn kept_files(kept: &Path) -> Vec<PathBuf> {
        let Ok(d) = std::fs::read_dir(kept) else {
            return Vec::new();
        };
        d.flatten()
            .map(|e| e.path())
            .filter(|p| !p.file_name().unwrap().to_string_lossy().starts_with('.'))
            .collect()
    }

    #[test]
    fn an_unmoved_head_and_base_reuse_the_kept_answer_and_a_moved_head_reads_again() {
        let s = Scratch::new("ahead-kept");
        let (wt, kept) = (branch_ahead(&s), s.0.join("kept"));
        let dir = wt.to_str().unwrap();
        assert_eq!(ahead_paths_kept(&kept, dir, "main"), vec!["a"]);
        let (head, tip) = commits(dir, "main").unwrap();
        let file = kept.join(format!("{head}-{tip}"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a");
        // A planted answer is returned as is: the second read ran no git walk (hc-2466).
        std::fs::write(&file, "planted").unwrap();
        assert_eq!(ahead_paths_kept(&kept, dir, "main"), vec!["planted"]);
        // NEGATIVE CONTROL: a new HEAD is a new key, so the walk runs again and is kept anew.
        std::fs::write(wt.join("c"), "c\n").unwrap();
        git(&wt, &["add", "c"]);
        git(&wt, &["commit", "-q", "-m", "c"]);
        assert_eq!(ahead_paths_kept(&kept, dir, "main"), vec!["a", "c"]);
        assert_eq!(kept_files(&kept).len(), 2);
    }

    #[test]
    fn a_kept_answer_past_keep_is_read_again() {
        let s = Scratch::new("ahead-old");
        let (wt, kept) = (branch_ahead(&s), s.0.join("kept"));
        let dir = wt.to_str().unwrap();
        ahead_paths_kept(&kept, dir, "main");
        let (head, tip) = commits(dir, "main").unwrap();
        let file = kept.join(format!("{head}-{tip}"));
        std::fs::write(&file, "planted").unwrap();
        let old = SystemTime::now() - KEEP - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert_eq!(ahead_paths_kept(&kept, dir, "main"), vec!["a"]);
    }

    #[test]
    fn a_failed_read_in_the_patch_walk_keeps_nothing() {
        let s = Scratch::new("ahead-broken");
        let (wt, kept) = (branch_ahead(&s), s.0.join("kept"));
        // main adds its own `a`, so the walk reads main's blob in `log -p`; that blob is then lost.
        git(&wt, &["checkout", "-q", "main"]);
        std::fs::write(wt.join("a"), "m\n").unwrap();
        git(&wt, &["add", "a"]);
        git(&wt, &["commit", "-q", "-m", "m"]);
        git(&wt, &["checkout", "-q", "feat"]);
        let dir = wt.to_str().unwrap();
        let blob = out(dir, &["rev-parse", "main:a"]).unwrap();
        let gd = out(dir, &["rev-parse", "--absolute-git-dir"]).unwrap();
        std::fs::remove_file(
            Path::new(&gd)
                .join("objects")
                .join(&blob[..2])
                .join(&blob[2..]),
        )
        .unwrap();
        assert_eq!(ahead_paths_kept(&kept, dir, "main"), vec!["a"]);
        // The failed `log -p` read as "not landed" for this pass only: nothing kept (code review).
        assert!(kept_files(&kept).is_empty());
    }

    #[test]
    fn a_base_that_does_not_resolve_keeps_nothing() {
        let s = Scratch::new("ahead-nobase");
        let (wt, kept) = (branch_ahead(&s), s.0.join("kept"));
        assert!(ahead_paths_kept(&kept, wt.to_str().unwrap(), "no-such-base").is_empty());
        assert!(kept_files(&kept).is_empty());
    }
}
