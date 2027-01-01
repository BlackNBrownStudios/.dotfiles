//! dotfiles-deploy --apply: the repair for each finding, and unfold, which turns a directory link
//! into the checkout into a directory of per-file links with its runtime entries moved out.

use super::classify::{
    at_or_under, is_cache, links_into_cache, prefixes, stow_unfold, untracked_under, walk, State,
};
use super::ignore::Ignore;
use super::stow::link;
use super::{
    basename, dev_of, dirname, git, home, is_link, is_repo_root, link_text, mkdir_parent, mode_of,
    nul_records, present, real, same_content, sorted,
};
use crate::acct::link::{readlink_f, shared_at};
use agent_core::paths::tilde;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// `cp -p from to`.
fn cp_p(from: &str, to: &str) -> bool {
    let mut cmd = std::process::Command::new("cp");
    cmd.args(["-p", "--", from, to]);
    fleet_base::status(&mut cmd).is_ok_and(|s| s.success())
}

/// `ln -sfn target at`, the link text as given.
fn ln_sfn(target: &str, at: &str) -> bool {
    if is_link(at) || Path::new(at).is_file() {
        let _ = fs::remove_file(at);
    }
    std::os::unix::fs::symlink(target, at).is_ok()
}

/// `find d -depth \( -type l -o -type d -empty \) -delete`, `d` itself last.
fn clear_links(d: &str) {
    let mut entries = walk(d);
    entries.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    for (p, dir, l) in entries {
        if l {
            let _ = fs::remove_file(&p);
        } else if dir {
            let _ = fs::remove_dir(&p);
        }
    }
    let _ = fs::remove_dir(d);
}

impl State {
    fn backup_root(&self) -> String {
        format!("{}/.local/state/dotfiles-deploy/backup", self.home)
    }

    /// `abs` is a path one of the two checkouts tracks.
    fn tracked_somewhere(&self, abs: &str) -> bool {
        [self.pub_dir.clone(), self.priv_dir.clone()]
            .iter()
            .any(|r| {
                is_repo_root(r)
                    && abs.strip_prefix(&format!("{r}/")).is_some_and(|rel| {
                        git(r, &["ls-files", "--error-unmatch", "--", rel]).is_some()
                    })
            })
    }

    fn ok(&mut self) -> bool {
        self.applied += 1;
        true
    }

    fn fail(&mut self) -> bool {
        self.failed += 1;
        false
    }

    /// A stow-unfolded submodule dir becomes one directory link; the per-file links go.
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a deployed path aside and swaps the built one in"
    )]
    fn collapse_unfold(&mut self, d: &str, src: &str, path: &str) -> bool {
        if !stow_unfold(d, src) {
            eprintln!(
                "  SKIP  {path} - the deployed thing is a DIRECTORY holding files of its own"
            );
            return false;
        }
        let aside = format!("{d}.dotfiles-deploy.{}", std::process::id());
        if fs::rename(d, &aside).is_err() {
            return false;
        }
        if stow_unfold(&aside, src) && link(d, src) {
            clear_links(&aside);
            if present(&aside) {
                eprintln!(
                    "  left      {} (not empty after the swap)",
                    tilde(Path::new(&aside))
                );
            }
            println!(
                "  linked    {} -> {} (was a link per file)",
                tilde(Path::new(d)),
                tilde(Path::new(src))
            );
            return true;
        }
        if is_link(d) {
            let _ = fs::remove_file(d);
        }
        let _ = fs::rename(&aside, d);
        eprintln!("  SKIP  {path} - the directory changed during the swap; put back");
        false
    }

    /// MIRROR: the copy becomes a link to the tracked source, backed up first when it differs.
    fn convert(&mut self, phys: &str, src: &str, path: &str) -> bool {
        if Path::new(phys).is_dir() {
            return if self.collapse_unfold(phys, src, path) {
                self.ok()
            } else {
                self.fail()
            };
        }
        if self.tracked_somewhere(phys) {
            eprintln!("  SKIP  {path} - the deployed copy at {phys} is TRACKED; refusing to delete repo source");
            return self.fail();
        }
        if !same_content(src, phys) {
            let backup = format!("{}/{}/{path}", self.backup_root(), self.stamp);
            if !mkdir_parent(&backup) || !cp_p(phys, &backup) {
                return self.fail();
            }
            println!("  backed up {path} -> {backup}");
        }
        if link(phys, src) {
            println!(
                "  linked    {} -> {}",
                tilde(Path::new(phys)),
                tilde(Path::new(src))
            );
            return self.ok();
        }
        self.fail()
    }

    /// MISSING: the link stow would write.
    fn attach(&mut self, tgt: &str, src: &str, path: &str) -> bool {
        let parent = dirname(tgt);
        if fs::create_dir_all(&parent).is_err() {
            return self.fail();
        }
        if self.tracked_somewhere(&format!("{}/{}", real(&parent), basename(tgt))) {
            eprintln!("  SKIP  {path} - would overwrite a TRACKED path");
            return self.fail();
        }
        if link(tgt, src) {
            println!(
                "  linked    {} -> {}",
                tilde(Path::new(tgt)),
                tilde(Path::new(src))
            );
            return self.ok();
        }
        self.fail()
    }

    /// FOLDED: the directory link at ~/<lp> becomes a directory of per-file links; runtime
    /// entries move out of the checkout, a build cache stays, twins of the other repo go. The
    /// fold also served every tracked path stow ignores, so each stays linked unless --drop names it.
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a deployed path aside and swaps the built one in"
    )]
    fn unfold(&mut self, lp: &str, repo: &str) -> bool {
        let h = home();
        let new = format!("{h}/{lp}.unfold-{}", self.stamp);
        let old = format!("{h}/{lp}.folded-{}", self.stamp);
        let at = format!("{h}/{lp}");
        let under = format!("{lp}/");
        let links: Vec<(String, String)> = self
            .manifest
            .iter()
            .filter(|e| e.path.starts_with(&under))
            .map(|e| (e.path.clone(), self.src_of(&e.dir, &e.path)))
            .collect();
        // Every path the checkout's own copy does not serve: the other repo's, and a link row's.
        let other: HashMap<String, String> = links
            .iter()
            .filter(|(p, src)| *src != format!("{repo}/{p}"))
            .cloned()
            .collect();
        let mut plan = sort_untracked(repo, lp, &other);
        if !plan.blockers.is_empty() {
            skip_paths(
                lp,
                "untracked path(s) git does not ignore, maybe work in progress",
                &plan.blockers,
            );
            return self.fail();
        }
        let mut ignored = self.sort_ignored(repo, lp, &links);
        plan.keeps = std::mem::take(&mut ignored.keeps);
        let Some(mode) = unfold_preflight(lp, repo, &new, &old, &at) else {
            return self.fail();
        };
        let mut moved = Vec::new();
        let done = build_unfolded(&new, mode, lp, repo, &links, &plan, &mut moved)
            && swap_in(&at, &old, &new);
        if !done {
            for e in &moved {
                let _ = fs::rename(
                    format!("{new}/{}", &e[lp.len() + 1..]),
                    format!("{repo}/{e}"),
                );
            }
            clear_links(&new);
            eprintln!("  FAIL  {lp} - unfold rolled back, the directory link is unchanged");
            return self.fail();
        }
        self.drop_twins(repo, &plan.twins, &other);
        for e in plan.expanded.iter().rev() {
            let _ = fs::remove_dir(format!("{repo}/{e}"));
        }
        move_runtime_out(repo, lp, &other, &h, &mut moved);
        print!(
            "  unfolded  ~/{lp}: {} link(s), {} runtime entr(ies) moved out of the checkout, {} twin(s) removed",
            links.len() + plan.keeps.len(),
            moved.len(),
            plan.twins.len()
        );
        if !plan.caches.is_empty() {
            print!(
                ", {} build cache(s) kept in the checkout",
                plan.caches.len()
            );
        }
        println!();
        if !settle_ignored(lp, &ignored) {
            return self.fail();
        }
        self.ok()
    }

    /// Where each tracked path under `lp` that stow ignores goes: linked as the fold served it, left
    /// out by --drop, or skill-deploy's. One a deploy path replaces, or whose file is gone, is neither.
    fn sort_ignored(&mut self, repo: &str, lp: &str, links: &[(String, String)]) -> Ignored {
        let mut ign = Ignore::load(repo);
        let served: HashSet<&str> = links.iter().map(|(p, _)| p.as_str()).collect();
        let mut out = Ignored::default();
        let spec = format!(":(literal){lp}");
        for e in nul_records(git(repo, &["ls-files", "-z", "--", &spec])) {
            if !ign.ignored(&e) || served.contains(e.as_str()) || !present(format!("{repo}/{e}")) {
                continue;
            }
            let drop = self.drops.iter_mut().find(|(d, _)| at_or_under(&e, d));
            if let Some((d, used)) = drop {
                *used = true;
                *out.dropped.entry(d.clone()).or_insert(0) += 1;
                continue;
            }
            if super::skills::owns(repo, &e) {
                out.skills = true;
                continue;
            }
            // A file among the skills is named alone: its directory's name would drop them too.
            let root = prefixes(&e)
                .into_iter()
                .find(|p| ign.ignored(p) && !at_or_under(&e, super::skills::DIR));
            *out.kept.entry(root.unwrap_or(&e).to_string()).or_insert(0) += 1;
            out.keeps.push(e);
        }
        out
    }

    /// Twins of the other repo's files go from this checkout; one that differs is backed up first.
    fn drop_twins(&mut self, repo: &str, twins: &[String], other: &HashMap<String, String>) {
        for e in twins {
            let re = format!("{repo}/{e}");
            if let Some(src) = other.get(e) {
                if Path::new(&re).is_file() && !is_link(&re) && !same_content(src, &re) {
                    let backup = format!("{}/{}/{e}", self.backup_root(), self.stamp);
                    if !(mkdir_parent(&backup) && cp_p(&re, &backup)) {
                        self.failed += 1;
                        continue;
                    }
                    println!("  backed up {e} -> {backup}");
                }
            }
            let _ = fs::remove_file(&re);
        }
    }

    /// STALE: the dangling link goes, and a unit it served that still runs is stopped first.
    fn prune(&mut self, l: &str, path: &str) -> bool {
        if !is_link(l) || Path::new(l).exists() {
            return true;
        }
        stop_gone_unit(path, "  ");
        if fs::remove_file(l).is_ok() || !present(l) {
            println!("  pruned    ~/{path} (dangling)");
            return self.ok();
        }
        self.fail()
    }

    /// RUNTIME: a directory link to an untracked checkout dir; the dir moves to where the link stood.
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a deployed path aside and swaps the built one in"
    )]
    fn move_runtime(&mut self, lp: &str, repo: &str) -> bool {
        let rd = format!("{repo}/{lp}");
        let spec = format!(":(literal){lp}");
        let untracked = git(
            repo,
            &["ls-files", "--others", "--exclude-standard", "--", &spec],
        )
        .is_some_and(|o| !o.is_empty());
        let clone =
            basename(&rd) == ".git" || walk(&rd).iter().any(|(p, _, _)| basename(p) == ".git");
        if untracked || clone {
            eprintln!("  SKIP  {lp} - it holds an untracked path git does not ignore, or a clone");
            return self.fail();
        }
        let at = format!("{}/{lp}", home());
        if dev_of(&rd) != dev_of(dirname(&at)) {
            eprintln!("  SKIP  {lp} - the checkout and $HOME are on different filesystems");
            return self.fail();
        }
        let Some(text) = link_text(&at) else {
            return self.fail();
        };
        if fs::remove_file(&at).is_ok() && fs::rename(&rd, &at).is_ok() {
            println!("  moved     ~/{lp} out of the checkout (runtime only)");
            return self.ok();
        }
        if !present(&at) {
            let _ = std::os::unix::fs::symlink(&text, &at);
        }
        eprintln!("  FAIL  {lp} - not moved, the directory link is restored");
        self.fail()
    }

    /// ABSLINK: the absolute link becomes the relative one stow writes.
    fn relink(&mut self, tgt: &str, src: &str, path: &str) -> bool {
        if link(tgt, src) {
            println!(
                "  relinked  ~/{path} -> {}",
                link_text(tgt).unwrap_or_default()
            );
            return self.ok();
        }
        self.fail()
    }

    /// The repair of every finding, in order. Some when one moved a SHARED entry of `~/.claude`
    /// (a link row relinking settings.json, an unfold of ~/.claude itself), listing each file a
    /// moved one resolved to before: the account homes link one hop to the file main resolved to
    /// when they were shared, so the caller re-shares them (ar-12446), then wakes each old file's
    /// watchers (ar-12459).
    pub fn apply_all(&mut self) -> Option<Vec<PathBuf>> {
        let mut shared: Option<Vec<PathBuf>> = None;
        for f in self.findings.clone() {
            let dir = self.dir_of(&f.owner);
            let src = self.src_of(&dir, &f.path);
            let entries = shared_at(&f.path);
            let was = resolved(&self.home, &entries);
            let moved = match f.status {
                "FOLDED" => {
                    let repo = self.fold_repo.get(&f.path).cloned().unwrap_or_default();
                    self.unfold(&f.path, &repo)
                }
                "MIRROR" => self.convert(&f.phys, &src, &f.path),
                "MISSING" => self.attach(&f.phys, &src, &f.path),
                "ABSLINK" | "MISLINKED" => self.relink(&f.phys, &src, &f.path),
                "STALE" => self.prune(&f.phys, &f.path),
                "RUNTIME" => self.move_runtime(&f.path, &dir),
                "UNBUILT" => {
                    println!(
                        "  unbuilt   ~/{}: only a build makes it run (dotfiles-autopull --now)",
                        f.path
                    );
                    false
                }
                _ => false,
            };
            if moved && !entries.is_empty() {
                let now = resolved(&self.home, &entries);
                let left = was.into_iter().zip(now).filter(|(w, n)| w != n);
                shared
                    .get_or_insert_with(Vec::new)
                    .extend(left.filter_map(|(w, _)| w));
            }
        }
        shared
    }
}

/// The file each path under `home` resolves to.
fn resolved(home: &str, paths: &[String]) -> Vec<Option<PathBuf>> {
    let at = |p: &String| readlink_f(&Path::new(home).join(p));
    paths.iter().map(at).collect()
}

/// `mv from to` onto nothing; a relative link that would break on the move is pointed at its
/// target absolutely.
#[allow(
    clippy::disallowed_methods,
    reason = "moves a deployed path aside and swaps the built one in"
)]
fn move_entry(from: &str, to: &str) -> bool {
    if present(to) || !mkdir_parent(to) {
        return false;
    }
    let t = if is_link(from) && link_text(from).is_some_and(|t| !t.starts_with('/')) {
        real(from)
    } else {
        String::new()
    };
    if fs::rename(from, to).is_err() {
        return false;
    }
    if !t.is_empty() && Path::new(&t).exists() && real(to) != t {
        ln_sfn(&t, to);
    }
    true
}

/// A systemd user timer or path unit whose file is gone (`path` relative to $HOME) is stopped while it
/// still runs, before a daemon-reload fails it (`Unit to trigger vanished`, ar-11101), and noted in the
/// runtime dir's gone-units/ so autopull starts it when the file is back (autopull units.rs back_units).
/// Left alone: a service, a unit whose file resolves, one not active, and one this user's manager loaded
/// from another path, so a scratch $HOME never stops a live unit. Says a failed stop; never fails.
/// The prune calls it, and the post-merge hook through `dotfiles-deploy stop-gone`.
pub fn stop_gone_unit(path: &str, indent: &str) {
    let unit = basename(path);
    if path != format!(".config/systemd/user/{unit}")
        || !(unit.ends_with(".timer") || unit.ends_with(".path"))
    {
        return;
    }
    let at = format!("{}/{path}", home());
    if Path::new(&at).exists() || fleet_base::which("systemctl").is_none() {
        return;
    }
    let show = |prop: &str| {
        let mut cmd = std::process::Command::new("systemctl");
        cmd.args(["--user", "show", unit, "-p", prop, "--value"])
            .stderr(std::process::Stdio::null());
        fleet_base::code_and_out(&mut cmd)
            .1
            .trim_end_matches('\n')
            .to_string()
    };
    if show("FragmentPath") != at || show("ActiveState") != "active" {
        return;
    }
    let mut stop = std::process::Command::new("systemctl");
    stop.args(["--user", "stop", unit])
        .stderr(std::process::Stdio::null());
    if fleet_base::status(&mut stop).is_ok_and(|s| s.success()) {
        let dir = fleet_base::runtime_dir().join("gone-units");
        if fs::create_dir_all(&dir).is_ok() {
            let gone = dir.join(unit);
            agent_core::files::report_write(&gone, fs::write(&gone, ""));
        }
        println!("{indent}stopped {unit}, its unit file is gone");
    } else {
        eprintln!(
            "{unit} lost its unit file and could not be stopped: systemctl --user stop {unit}"
        );
    }
}

/// Where each untracked entry under ~/<lp> goes when the fold is undone.
#[derive(Default)]
struct UnfoldPlan {
    twins: Vec<String>,
    moves: Vec<String>,
    blockers: Vec<String>,
    expanded: Vec<String>,
    caches: Vec<String>,
    keeps: Vec<String>,
}

/// The tracked paths stow ignores under a fold, counted by the path the ignore list names.
#[derive(Default)]
struct Ignored {
    keeps: Vec<String>,
    kept: BTreeMap<String, usize>,
    dropped: BTreeMap<String, usize>,
    /// It holds skills, which skill-deploy links.
    skills: bool,
}

/// Names what an unfold did with the tracked paths stow ignores, and links the skills among them.
fn settle_ignored(lp: &str, ignored: &Ignored) -> bool {
    for (root, n) in &ignored.kept {
        println!("  kept      ~/{root}: {n} tracked path(s) stow ignores, linked as the fold served them (--drop {root} leaves them out)");
    }
    for (root, n) in &ignored.dropped {
        println!("  dropped   ~/{root}: {n} tracked path(s) left $HOME, as --drop says");
    }
    if ignored.skills && super::skills::cli(&[]) != 0 {
        eprintln!("  FAIL  {lp} - skill-deploy did not link every skill the fold served");
        return false;
    }
    true
}

/// Sorts the checkout's untracked entries under `lp`, descending into a directory that holds
/// the other repo's paths.
fn sort_untracked(repo: &str, lp: &str, other: &HashMap<String, String>) -> UnfoldPlan {
    let other_under = |e: &str| {
        let p = format!("{e}/");
        other.keys().any(|k| k.starts_with(&p))
    };
    let mut queue: std::collections::VecDeque<String> = untracked_under(repo, lp)
        .into_iter()
        .map(|e| e.trim_end_matches('/').to_string())
        .collect();
    let mut plan = UnfoldPlan::default();
    while let Some(e) = queue.pop_front() {
        let re = format!("{repo}/{e}");
        let real_dir = Path::new(&re).is_dir() && !is_link(&re);
        if other.contains_key(&e) || (is_link(&re) && other_under(&e)) {
            plan.twins.push(e);
        } else if Path::new(&format!("{re}/.git")).exists() {
            plan.blockers.push(format!("{e}/ (a clone)"));
        } else if e == lp || (real_dir && other_under(&e)) {
            let kids = fs::read_dir(&re)
                .map(|rd| {
                    rd.flatten()
                        .map(|k| format!("{re}/{}", k.file_name().to_string_lossy()))
                        .collect()
                })
                .unwrap_or_default();
            for k in sorted(kids) {
                queue.push_back(k[repo.len() + 1..].to_string());
            }
            plan.expanded.push(e);
        } else if real_dir {
            let spec = format!(":(literal){e}/");
            let args = ["ls-files", "--others", "--exclude-standard", "--", &spec];
            if git(repo, &args).is_some_and(|o| !o.is_empty()) {
                plan.blockers.push(format!("{e}/"));
            } else if is_cache(&re) {
                plan.caches.push(e);
            } else {
                plan.moves.push(e);
            }
        } else if links_into_cache(&re) || git(repo, &["check-ignore", "-q", "--", &e]).is_some() {
            plan.moves.push(e);
        } else {
            plan.blockers.push(e);
        }
    }
    plan
}

fn skip_paths(lp: &str, what: &str, paths: &[String]) {
    eprintln!(
        "  SKIP  {lp} - {} {what}: {}",
        paths.len(),
        paths.iter().take(5).cloned().collect::<Vec<_>>().join(" ")
    );
}

/// The checkout dir's mode, None (after a SKIP line) when the unfold cannot be done safely.
fn unfold_preflight(lp: &str, repo: &str, new: &str, old: &str, at: &str) -> Option<u32> {
    if present(new) || present(old) {
        eprintln!("  SKIP  {lp} - {new} or {old} already exists");
        return None;
    }
    if dev_of(format!("{repo}/{lp}")) != dev_of(dirname(at)) {
        eprintln!("  SKIP  {lp} - the checkout and $HOME are on different filesystems");
        return None;
    }
    mode_of(format!("{repo}/{lp}"))
}

/// Fills `new` with the per-file links, the kept paths stow ignores and the moved runtime entries;
/// each entry moved is recorded in `moved` so a failure can put it back.
fn build_unfolded(
    new: &str,
    mode: u32,
    lp: &str,
    repo: &str,
    links: &[(String, String)],
    plan: &UnfoldPlan,
    moved: &mut Vec<String>,
) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if fs::create_dir(new).is_err() {
        return false;
    }
    let _ = fs::set_permissions(new, fs::Permissions::from_mode(mode));
    let rest = |p: &str| p[lp.len() + 1..].to_string();
    for (path, src) in links {
        let c = format!("{new}/{}", rest(path));
        if !(mkdir_parent(&c) && link(&c, src)) {
            return false;
        }
    }
    for e in &plan.keeps {
        let c = format!("{new}/{}", rest(e));
        let src = format!("{repo}/{e}");
        // An absolute link (an enable into /usr/lib) keeps its text, as systemd reads it.
        let linked = match link_text(&src).filter(|t| t.starts_with('/')) {
            Some(t) => mkdir_parent(&c) && std::os::unix::fs::symlink(t, &c).is_ok(),
            None => mkdir_parent(&c) && link(&c, &src),
        };
        if !linked {
            return false;
        }
    }
    for e in &plan.moves {
        if !move_entry(&format!("{repo}/{e}"), &format!("{new}/{}", rest(e))) {
            return false;
        }
        moved.push(e.clone());
    }
    true
}

/// The built directory replaces the directory link at `at`; the link is restored on failure.
#[allow(
    clippy::disallowed_methods,
    reason = "moves a deployed path aside and swaps the built one in"
)]
fn swap_in(at: &str, old: &str, new: &str) -> bool {
    if fs::rename(at, old).is_err() {
        return false;
    }
    if fs::rename(new, at).is_ok() {
        let _ = fs::remove_file(old);
        return true;
    }
    let _ = fs::rename(old, at);
    false
}

/// Ignored runtime entries left in the checkout under `lp` move out to $HOME.
fn move_runtime_out(
    repo: &str,
    lp: &str,
    other: &HashMap<String, String>,
    h: &str,
    moved: &mut Vec<String>,
) {
    for e in untracked_under(repo, lp) {
        let e = e.trim_end_matches('/').to_string();
        let re = format!("{repo}/{e}");
        if !other.contains_key(&e)
            && !is_cache(&re)
            && git(repo, &["check-ignore", "-q", "--", &e]).is_some()
            && move_entry(&re, &format!("{h}/{e}"))
        {
            moved.push(e);
        }
    }
}
