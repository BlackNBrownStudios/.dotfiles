//! A repo's trunk and base refs, the branch a cut starts on, the dirty and husk checks, the srt
//! placeholders, submodules, and the editor and pid checks. Each answers one `agent-core wt` verb.

use super::{git, git_ok};
use agent_core::forge::remote::{self, Hosts, NotForgejo};
use agent_core::merge_proof;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// The remote this repo lands on: its Forgejo remote when it is Forgejo-canonical (forge_remote,
/// the rule agent-land and fleet-sessions share), else origin. home-config's origin is the GitHub
/// mirror, which lags the forge, and razer-laptop's clone has no origin at all: `fetch origin`
/// failed every dispatch start there and cut each session off a local master 414 commits behind
/// forgejo/master (ar-3218, 2026-11-24).
pub fn trunk_remote(repo: &str) -> String {
    match remote::forge_remote(repo, &Hosts::from_env(), &remote::state_dir()) {
        Ok((r, _)) => r,
        Err(NotForgejo::GitHub) => "origin".into(),
        Err(NotForgejo::Unlisted) => {
            crate::panel::warn("wt", &format!("{repo} is Forgejo-canonical but no remote is on SO_FORGEJO_HOSTS; using origin"));
            "origin".into()
        }
    }
}

/// What this repo calls its trunk. `git config wt.trunk <branch>` wins over the trunk remote's
/// default (merge_proof_branch), for a repo whose GitHub default is not where work lands:
/// bnb/platform defaults to `main` (production manifests) but merges into `develop`, and cutting
/// from main put every agent on a stale base. A repo with no remote ref to read (a local-only one)
/// takes its local branch of a conventional name, so its worktrees are still cut and reaped.
pub fn default_branch(repo: &str) -> Option<String> {
    if let Some(b) = git(repo, &["config", "--get", "wt.trunk"]).filter(|b| !b.is_empty()) {
        return Some(b);
    }
    let remote = trunk_remote(repo);
    merge_proof::merge_proof_branch(repo, &remote, &merge_proof::env_branch()).or_else(|| {
        merge_proof::NAMES
            .iter()
            .find(|b| {
                git_ok(
                    repo,
                    &[
                        "show-ref",
                        "--verify",
                        "--quiet",
                        &format!("refs/heads/{b}"),
                    ],
                )
            })
            .map(|b| b.to_string())
    })
}

/// `<trunk remote>/<branch>` when that ref exists, else the local `<branch>` (offline, or a fixture
/// repo with no remote); None for neither.
pub fn base_ref(repo: &str, branch: &str) -> Option<String> {
    let remote = trunk_remote(repo);
    let exists = |r: &str| git_ok(repo, &["rev-parse", "--verify", "--quiet", r]);
    let on_remote = format!("{remote}/{branch}");
    if exists(&on_remote) {
        Some(on_remote)
    } else {
        exists(branch).then(|| branch.to_string())
    }
}

/// The UTC stamp a cut's branch carries: `date -u +%y%m%d-%H%M%S`.
pub fn stamp_now() -> String {
    let z = fleet_base::clock::utc_z(agent_core::now()); // 2026-12-30T08:16:45Z
    format!(
        "{}{}{}-{}{}{}",
        &z[2..4],
        &z[5..7],
        &z[8..10],
        &z[11..13],
        &z[14..16],
        &z[17..19]
    )
}

/// The branch a cut of slot `n` starts on: `agent-<n>-<stamp>`, a name no earlier cut used, local or
/// on a remote (a counter follows when one did, as two cuts of a slot in one second do). The slot
/// number is reused; a branch name never is. GitHub keeps a PR's head after the PR merges or closes,
/// so a reused `agent-N` met an old origin/agent-N: the push was rejected non-fast-forward and
/// `gh pr create` opened a PR on the stale head (dotfiles #1546, #1579, #1650, #1661, #1666; ar-1121).
pub fn branch_name(repo: &str, n: &str, stamp: &str) -> String {
    let remote = trunk_remote(repo);
    let stem = format!("agent-{n}-{stamp}");
    let taken = |b: &str| {
        let refs = [
            format!("refs/heads/{b}"),
            format!("refs/remotes/origin/{b}"),
            format!("refs/remotes/{remote}/{b}"),
        ];
        git_ok(repo, &["show-ref", "--quiet", &refs[0], &refs[1], &refs[2]])
    };
    let mut b = stem.clone();
    let mut i = 1;
    while taken(&b) {
        i += 1;
        b = format!("{stem}-{i}");
    }
    b
}

/// Whole cache dirs and a few named files that a Unity editor, Claude Code or pnpm rewrites into a
/// project it still has open after the worktree was removed.
const HUSK_CACHES: [&str; 6] = [
    "Library",
    "Logs",
    "Temp",
    "obj",
    "UserSettings",
    "node_modules",
];
const HUSK_FILES: [&str; 4] = [
    ".claude/settings.local.json",
    "Packages/manifest.json",
    "Packages/packages-lock.json",
    "pnpm-lock.yaml",
];

/// `path` has no .git and holds nothing but what a tool rewrote after the worktree was removed
/// (HUSK_CACHES, HUSK_FILES). Such a dir is no worktree, so nothing git-based ever reaped it, and it
/// pinned its agent-N slot for good: 2026-11-03, 15 of them, eight holding a slot number. Anything
/// else in a git-less dir may be someone's only copy of their work, so it stays out.
pub fn is_husk(path: &str) -> bool {
    let root = Path::new(path);
    if !root.is_dir() || root.join(".git").exists() {
        return false;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    entries.flatten().all(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("..") || HUSK_CACHES.contains(&name.as_str()) {
            return true;
        }
        // Only a named file or its parent dir is walked; any other entry, even an empty dir, is kept.
        let dir_prefix = format!("{name}/");
        if !HUSK_FILES
            .iter()
            .any(|f| *f == name || f.starts_with(&dir_prefix))
        {
            return false;
        }
        let mut files = Vec::new();
        non_dirs(&e.path(), &mut files);
        files.iter().all(|f| {
            let rel = f
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_default();
            HUSK_FILES.contains(&rel.as_str())
        })
    })
}

/// Every entry under `p` (`p` itself included) that is not a directory, symlinks unfollowed: `find p ! -type d`.
fn non_dirs(p: &Path, out: &mut Vec<std::path::PathBuf>) {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            for e in fs::read_dir(p).into_iter().flatten().flatten() {
                non_dirs(&e.path(), out);
            }
        }
        Ok(_) => out.push(p.to_path_buf()),
        Err(_) => {}
    }
}

/// Splits `line` as bash's `read -r a b ...` does into `n` fields, the last taking the rest.
fn read_fields(line: &str, n: usize) -> Vec<&str> {
    let mut out = Vec::with_capacity(n);
    let mut rest = line.trim_start();
    while out.len() + 1 < n && !rest.is_empty() {
        let end = rest.find([' ', '\t']).unwrap_or(rest.len());
        out.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    out.push(rest.trim_end());
    out.resize(n, "");
    out
}

/// The uncommitted changes in `path` that are WORK, or git's first error line when its status fails.
/// Three shapes are not counted. An srt placeholder ([`srt_placeholder`]) is a mount point a dead
/// sandbox left. A submodule left on an older commit after its superproject moved (`SC..`: commit
/// changed, nothing modified or untracked inside, nothing staged) whose checkout is on one of its
/// remotes is a stale pointer, not work: counting it pinned 17 of 29 unity-core-playground slots.
/// A submodule cloned but never checked out ([`submodule_unfilled`]), its HEAD on a remote, has
/// nothing to lose: counting it held 3 trees past 7 days on the workstation, 2026-12-29 (ar-12006).
/// A status that FAILS is not a clean tree: reading it as 0 let a razer-laptop slot whose submodule
/// .git a canary run had overwritten read clean and land, and dispatch picked it on every pass (ar-6220).
pub fn dirty_count(path: &str, masks: &Masks) -> Result<usize, String> {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(path)
        .args(["status", "--porcelain=v2"])
        .stdin(Stdio::null());
    let out = fleet_base::output(&mut c).map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        let (err, so) = (
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout),
        );
        let msg = if err.is_empty() { so } else { err };
        return Err(msg.lines().next().unwrap_or_default().to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut n = 0;
    for line in text.lines() {
        let f = read_fields(line, 9);
        let (kind, xy, sub, p) = (f[0], f[1], f[2], f[8]);
        if !matches!(kind, "1" | "2" | "u" | "?") {
            continue;
        }
        // An untracked path is in `xy`; a further field means it held a space, which no mask has.
        if kind == "?" && sub.is_empty() && srt_placeholder(path, xy, masks) {
            continue;
        }
        let sub_dir = format!("{path}/{p}");
        if kind == "1" && xy == ".M" && sub == "SC.." && submodule_pushed(&sub_dir, "HEAD") {
            continue;
        }
        let unfilled_shape = sub.len() == 4 && sub.starts_with('S') && &sub[2..] == "M.";
        if kind == "1"
            && xy == ".M"
            && unfilled_shape
            && submodule_unfilled(&sub_dir)
            && submodule_pushed(&sub_dir, "HEAD")
        {
            continue;
        }
        n += 1;
    }
    Ok(n)
}

/// srt's mask names, one per path relative to the cwd, read once per process ([`Masks::get`]).
/// srt (sandbox-runtime) creates an empty file at each "dangerous" name the cwd lacks (.bash_profile,
/// .mcp.json, .idea ...) as a bwrap mount point, and deletes them when its command ends. A death it
/// cannot catch (SIGKILL, a reboot) leaves them, untracked: on razer-laptop six such files held
/// eight dotfiles trees as dirty (ar-9559).
#[derive(Default)]
pub struct Masks(std::cell::OnceCell<Vec<String>>);

impl Masks {
    /// The names: `WT_SRT_MASKS` when set (tests), else srt's own package, never a copy, so an srt
    /// upgrade cannot leave the list stale. With no srt, or a failed import (said on stderr), the
    /// list is empty and every placeholder counts as work again (fails closed). The list is cached
    /// in a file keyed by the module's path, inode, size and mtime (npm gives every file the same
    /// mtime, so the inode is what an upgrade changes); node runs once per install.
    pub fn get(&self) -> &[String] {
        self.0.get_or_init(|| match std::env::var("WT_SRT_MASKS") {
            Ok(v) => v
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect(),
            Err(_) => srt_masks_read(),
        })
    }
}

fn srt_masks_read() -> Vec<String> {
    let Some(pkg) = crate::which("srt").and_then(|p| fs::canonicalize(p).ok()) else {
        return Vec::new();
    };
    let pkg = pkg.to_string_lossy().into_owned();
    let src = format!(
        "{}/dist/sandbox/sandbox-utils.js",
        pkg.split_once("/dist/").map_or(pkg.as_str(), |(a, _)| a)
    );
    let stat = fs::metadata(&src)
        .map(|m| format!("{} {} {}", m.ino(), m.len(), m.mtime()))
        .unwrap_or_default();
    let key = format!("{src} {stat}");
    let cache = agent_core::paths::env_path("XDG_CACHE_HOME")
        .unwrap_or_else(|| {
            agent_core::paths::env_path("HOME")
                .unwrap_or_default()
                .join(".cache")
        })
        .join("wt/srt-masks");
    if let Ok(text) = fs::read_to_string(&cache) {
        let mut lines = text.lines();
        if lines.next() == Some(key.as_str()) {
            let rest: Vec<String> = lines.map(str::to_string).collect();
            if !rest.is_empty() {
                return rest;
            }
        }
    }
    const IMPORT: &str = r#"const { pathToFileURL } = await import("node:url"); const m = await import(pathToFileURL(process.argv[1])); console.log([...m.DANGEROUS_FILES, ...m.getDangerousDirectories()].join("\n"))"#;
    let mut c = Command::new("node");
    c.args(["--input-type=module", "-e", IMPORT, &src])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let masks: Vec<String> = fleet_base::output(&mut c)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if masks.is_empty() {
        eprintln!("wt: no mask list from srt at {src}; its placeholders count as work");
        return masks;
    }
    if let Some(dir) = cache.parent() {
        let tmp = cache.with_extension(format!("{}", std::process::id()));
        let body = format!("{key}\n{}\n", masks.join("\n"));
        let _ = fs::create_dir_all(dir)
            .and_then(|()| fs::write(&tmp, body))
            .and_then(|()| fs::rename(&tmp, &cache));
    }
    masks
}

/// `rel` in `tree` is an srt placeholder: an empty regular file at a mask name, or a directory above
/// a mask name that holds only placeholders. Never a symlink. The file tests run first, so the mask
/// list is read only for an empty file or a directory of nothing but empty files and directories.
fn srt_placeholder(tree: &str, rel: &str, masks: &Masks) -> bool {
    let rel = rel.strip_suffix('/').unwrap_or(rel);
    let p = Path::new(tree).join(rel);
    let Ok(m) = fs::symlink_metadata(&p) else {
        return false;
    };
    if m.file_type().is_symlink() {
        false
    } else if m.is_file() {
        m.len() == 0 && masks.get().iter().any(|k| k == rel)
    } else if m.is_dir() {
        if !only_empty_files(&p) {
            return false;
        }
        let under = format!("{rel}/");
        if !masks.get().iter().any(|k| k.starts_with(&under)) {
            return false;
        }
        fs::read_dir(&p).into_iter().flatten().flatten().all(|e| {
            srt_placeholder(
                tree,
                &format!("{rel}/{}", e.file_name().to_string_lossy()),
                masks,
            )
        })
    } else {
        false
    }
}

/// Everything under the dir `p` is an empty regular file or a directory.
fn only_empty_files(p: &Path) -> bool {
    fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .all(|e| match fs::symlink_metadata(e.path()) {
            Ok(m) if m.is_dir() => only_empty_files(&e.path()),
            Ok(m) => m.is_file() && m.len() == 0,
            Err(_) => false,
        })
}

/// Delete the untracked srt placeholders in `tree`, so `git worktree remove` and `git switch` meet no
/// untracked file. Only empty files and empty directories are ever deleted, srt's own cleanup rule.
pub fn srt_unmask(tree: &str, masks: &Masks) {
    let Some(list) = git(
        tree,
        &[
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--directory",
            "--no-empty-directory",
        ],
    ) else {
        return;
    };
    for rel in list.split('\0').filter(|r| !r.is_empty()) {
        let rel = rel.strip_suffix('/').unwrap_or(rel);
        if srt_placeholder(tree, rel, masks) {
            delete_empty(&Path::new(tree).join(rel));
        }
    }
}

/// `find p -depth -empty -delete`: empty files, then each directory left empty, bottom up.
fn delete_empty(p: &Path) {
    let Ok(m) = fs::symlink_metadata(p) else {
        return;
    };
    if m.is_dir() {
        for e in fs::read_dir(p).into_iter().flatten().flatten() {
            delete_empty(&e.path());
        }
        let _ = fs::remove_dir(p);
    } else if m.is_file() && m.len() == 0 {
        let _ = fs::remove_file(p);
    }
}

/// `rev` (the submodule's checked-out commit for HEAD) is on a remote ref of `dir`.
pub fn submodule_pushed(dir: &str, rev: &str) -> bool {
    git(
        dir,
        &[
            "for-each-ref",
            "--count=1",
            "--contains",
            rev,
            "refs/remotes",
        ],
    )
    .is_some_and(|o| !o.is_empty())
}

/// `(name, path)` of each submodule in `path`'s .gitmodules.
pub fn submodule_list(path: &str) -> Vec<(String, String)> {
    let Some(out) = git(
        path,
        &[
            "config",
            "-z",
            "-f",
            ".gitmodules",
            "--get-regexp",
            r"^submodule\..*\.path$",
        ],
    ) else {
        return Vec::new();
    };
    out.split('\0')
        .filter_map(|rec| {
            let (key, sub) = rec.split_once('\n')?;
            let name = key.strip_prefix("submodule.").unwrap_or(key);
            Some((
                name.strip_suffix(".path").unwrap_or(name).to_string(),
                sub.to_string(),
            ))
        })
        .collect()
}

/// Restore from .gitmodules any submodule URL that names a module store under a .git dir. That config
/// is shared by every worktree, a store is one clone's private state and never a remote, and git
/// refuses a local path for a submodule clone, so one such value broke every clone in the repo
/// (2026-11-08, unity-core-playground). Any other URL, a deliberate local mirror included, is left alone.
pub fn heal_submodule_urls(path: &str) {
    for (name, sub) in submodule_list(path) {
        let Some(url) = git(path, &["config", "--get", &format!("submodule.{name}.url")]) else {
            continue;
        };
        let store = url
            .find("/.git/")
            .is_some_and(|i| url[i + 6..].contains("modules/"));
        if !store {
            continue;
        }
        crate::panel::warn("wt", &format!("{sub} had the URL {url} in the shared git config; restoring the one in .gitmodules"));
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(path)
            .args(["submodule", "sync", "--quiet", "--", &sub]);
        // its output is a message to the reader, never this verb's answer
        c.stdin(Stdio::null()).stdout(std::io::stderr());
        if !fleet_base::status(&mut c).is_ok_and(|s| s.success()) {
            crate::panel::warn("wt", &format!("could not restore the URL of {sub}"));
        }
    }
}

/// The submodules git was asked to fill (a URL in the config) that have no checkout in `path`: never
/// cloned, or cloned and never checked out.
pub fn empty_submodules(path: &str) -> Vec<String> {
    submodule_list(path)
        .into_iter()
        .filter(|(name, _)| {
            git(path, &["config", "--get", &format!("submodule.{name}.url")]).is_some()
        })
        .filter(|(_, sub)| {
            let d = format!("{path}/{sub}");
            !(Path::new(&d).join(".git").exists() && !submodule_unfilled(&d))
        })
        .map(|(_, sub)| sub)
        .collect()
}

/// `dir` is a submodule clone with no index: cloned but never checked out (the pinned commit was not
/// in the clone, or the checkout was cut short). The .git test first: without one, git answers for
/// the enclosing worktree.
pub fn submodule_unfilled(dir: &str) -> bool {
    Path::new(dir).join(".git").exists()
        && !git(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )
        .is_some_and(|i| !i.is_empty() && Path::new(&i).exists())
}

/// The first linked worktree of any initialised submodule of `path`, None when there are none. A
/// worktree cut from a submodule keeps its git dir INSIDE this worktree's .git/modules, so removing
/// this one orphans that one. One whose dir is gone (git marks it prunable) holds nothing but its
/// HEAD, so it counts only while that commit is on no remote ref: counting every one kept a tree for
/// good over a scratch worktree deleted with its /tmp dir (2026-11-07). The main worktree is the
/// first record, skipped by position: git names a submodule's by its .git/modules dir.
pub fn submodule_worktrees(path: &str) -> Option<String> {
    let status = git(path, &["submodule", "status"]).unwrap_or_default();
    for line in status.lines() {
        let sub = read_fields(line, 3)[1];
        let dir = format!("{path}/{sub}");
        if sub.is_empty() || !Path::new(&dir).join(".git").exists() {
            continue;
        }
        let list = git(&dir, &["worktree", "list", "--porcelain"]).unwrap_or_default();
        for rec in list.split("\n\n").skip(1) {
            let (mut wt, mut head, mut prunable) = ("", "-", false);
            for l in rec.lines() {
                if let Some(p) = l.strip_prefix("worktree ") {
                    wt = p;
                } else if let Some(h) = l.strip_prefix("HEAD ") {
                    head = h;
                } else if l.starts_with("prunable") {
                    prunable = true;
                }
            }
            if rec.trim().is_empty() {
                continue;
            }
            if !prunable {
                return Some(wt.to_string());
            }
            if submodule_pushed(&dir, head) {
                continue;
            }
            let short: String = head.chars().take(12).collect();
            return Some(format!(
                "{wt} (its dir is gone and {short} is on no remote)"
            ));
        }
    }
    None
}

/// `WT_PROC_ROOT` (a test's fake /proc), else /proc.
pub(crate) fn proc_root() -> String {
    crate::env_set("WT_PROC_ROOT").unwrap_or_else(|| "/proc".into())
}

/// The pids whose working directory (`link` cwd) or executable (`link` exe) is `path` or below,
/// in name order (a glob of /proc). A process of another user cannot be read, and is not ours to keep the tree for.
pub fn pids_inside(path: &str, link: &str) -> Vec<String> {
    pids_inside_of(&proc_root(), path, link)
}

fn pids_inside_of(root: &str, path: &str, link: &str) -> Vec<String> {
    let under = format!("{path}/");
    let mut pids: Vec<String> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .filter(|n| {
            fs::read_link(Path::new(root).join(n).join(link)).is_ok_and(|t| {
                let t = t.to_string_lossy();
                t == path || t.starts_with(&under)
            })
        })
        .collect();
    pids.sort();
    pids
}

/// A Unity editor has `path` open. An editor holds no tmux pane, so the session checks miss it, and
/// deleting a project under it loses its scene edits. Hub-launched editors run as
/// unityhub-unity-editor-* with a lowercase -projectpath. An editor's working directory is its
/// project, so one opened through a symlink or a differently spelled path counts too.
pub fn editor_open(path: &str) -> bool {
    let root = proc_root();
    let unity = |comm: &str| comm.starts_with("Unity") || comm.starts_with("unityhub-unity");
    if pids_inside(path, "cwd").iter().any(|pid| {
        fs::read_to_string(Path::new(&root).join(pid).join("comm"))
            .is_ok_and(|c| unity(c.trim_end_matches('\n')))
    }) {
        return true;
    }
    let mut c = Command::new("ps");
    c.args(["-eo", "comm=,args="])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let Ok(out) = fleet_base::output(&mut c) else {
        return false;
    };
    let with_space = format!("{path} ");
    String::from_utf8_lossy(&out.stdout).lines().any(|line| {
        if !unity(line.split_whitespace().next().unwrap_or_default()) {
            return false;
        }
        // By text, not by field: a project path may hold spaces.
        let Some(at) = line.to_ascii_lowercase().find(" -projectpath ") else {
            return false;
        };
        let rest = &line[at + 14..];
        rest == path || rest.starts_with(&with_space)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wt::fixture::{repo, run, Scratch};

    #[test]
    fn read_fields_keeps_the_rest_in_the_last() {
        assert_eq!(read_fields("1 .M SC.. a b c d e my file", 9)[8], "my file");
        assert_eq!(read_fields("? new file", 9)[..3], ["?", "new", "file"]);
        assert_eq!(read_fields("? x", 9)[2], "");
    }

    #[test]
    fn a_cut_whose_stamped_name_is_taken_gets_a_counter() {
        let t = Scratch::new("wt-branch");
        let main = repo(&t.0);
        let m = main.to_str().unwrap();
        assert_eq!(
            branch_name(m, "1", "261110-120000"),
            "agent-1-261110-120000"
        );
        run(&main, &["branch", "agent-1-261110-120000"]);
        assert_eq!(
            branch_name(m, "1", "261110-120000"),
            "agent-1-261110-120000-2"
        );
        run(
            &main,
            &["push", "--quiet", "origin", "main:agent-1-261110-120000-2"],
        );
        run(&main, &["fetch", "--quiet", "origin"]);
        assert_eq!(
            branch_name(m, "1", "261110-120000"),
            "agent-1-261110-120000-3"
        );
    }

    #[test]
    fn the_stamp_is_yymmdd_hhmmss() {
        let s = stamp_now();
        assert_eq!(s.len(), 13);
        assert!(
            s.bytes().enumerate().all(|(i, b)| if i == 6 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }),
            "{s}"
        );
    }

    #[test]
    fn a_husk_holds_only_caches_and_named_files() {
        let t = Scratch::new("wt-husk");
        let d = t.0.join("tree");
        fs::create_dir_all(d.join("Library/x")).unwrap();
        fs::create_dir_all(d.join(".claude")).unwrap();
        fs::write(d.join(".claude/settings.local.json"), "{}").unwrap();
        let p = d.to_str().unwrap();
        assert!(is_husk(p));
        fs::write(d.join(".claude/notes.md"), "mine").unwrap();
        assert!(!is_husk(p), "a file not named is someone's work");
        fs::remove_file(d.join(".claude/notes.md")).unwrap();
        fs::create_dir(d.join("empty")).unwrap();
        assert!(!is_husk(p), "even an empty dir not named is kept");
        fs::remove_dir(d.join("empty")).unwrap();
        fs::write(d.join(".git"), "gitdir: x").unwrap();
        assert!(!is_husk(p), "a dir with a .git is a worktree");
    }

    #[test]
    fn pids_inside_matches_the_path_and_below_only() {
        let t = Scratch::new("wt-proc");
        let proc_dir = t.0.join("proc");
        for (pid, target) in [
            ("10", "/w/a"),
            ("11", "/w/a/sub"),
            ("12", "/w/ab"),
            ("13", "/w/a[1]"),
        ] {
            fs::create_dir_all(proc_dir.join(pid)).unwrap();
            std::os::unix::fs::symlink(target, proc_dir.join(pid).join("cwd")).unwrap();
        }
        fs::create_dir_all(proc_dir.join("self")).unwrap();
        let root = proc_dir.to_str().unwrap();
        assert_eq!(pids_inside_of(root, "/w/a", "cwd"), ["10", "11"]);
        assert_eq!(
            pids_inside_of(root, "/w/a[1]", "cwd"),
            ["13"],
            "the path is literal, never a glob"
        );
        assert!(pids_inside_of(root, "/w/a", "exe").is_empty());
    }

    #[test]
    fn a_placeholder_is_an_empty_file_at_a_mask_or_a_dir_of_them() {
        let t = Scratch::new("wt-srt");
        let d = t.0.to_str().unwrap();
        let masks = Masks::default();
        masks
            .0
            .set(vec![".profile".into(), ".claude/commands".into()])
            .unwrap();
        fs::write(t.0.join(".profile"), "").unwrap();
        assert!(srt_placeholder(d, ".profile", &masks));
        fs::write(t.0.join(".profile"), "export X=1").unwrap();
        assert!(
            !srt_placeholder(d, ".profile", &masks),
            "a file with text is work"
        );
        // srt mounts an empty file at a directory mask too, in the dirs it makes above it
        fs::create_dir_all(t.0.join(".claude")).unwrap();
        fs::write(t.0.join(".claude/commands"), "").unwrap();
        assert!(srt_placeholder(d, ".claude/", &masks));
        fs::write(t.0.join(".claude/other"), "").unwrap();
        assert!(
            !srt_placeholder(d, ".claude", &masks),
            "an empty file at no mask name is work"
        );
        fs::remove_file(t.0.join(".claude/other")).unwrap();
        super::super::fixture::run(&t.0, &["init", "-q"]);
        srt_unmask(d, &masks);
        assert!(
            !t.0.join(".claude").exists(),
            "unmask deletes the placeholders git lists as untracked"
        );
        assert!(t.0.join(".profile").exists(), "a file with text stays");
    }
}
