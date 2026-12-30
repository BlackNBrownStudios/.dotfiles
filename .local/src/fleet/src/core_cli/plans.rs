//! `agent-core plans archive [--yes]`: the plan store's janitor. Interactive by default; `--yes` for
//! the nightly plan-archive runner (private agentctl/agents/plan-archive.conf).
//!
//! - A project dir whose newest `*.md` (links followed) is older than `STALE_DAYS` (60) moves into
//!   `_archive/`, one level deeper, so each relative link into `_live` gains a `../`.
//! - A `_live` plan with every phase done ([`crate::plans::counts`]: deferred phases and a superseded
//!   plan count as done) and no change in more than `LIVE_DAYS` (14) days moves to `_archive/_live`,
//!   its links with it: a project entry (`../_live/<name>`) goes, since a project's list is its open
//!   work; an archived project's entry (`../../_live/<name>`) drops a `../`; an alias in `_live`
//!   moves along beside its plan, or, its name taken there, stays and points at the archived plan.
//! - Loose `*.md` at the root go to `_archive/_root/`; a `.dotfiles/` dir merges into `dotfiles/`.
//! - A plan outside `_archive` with a phase still open and no change in `LIVE_DAYS` days is listed,
//!   never moved: ticking a landed phase or marking the rest `[-]` is a judgment (planning.md).
//!
//! Under agentctl (`AGENTCTL_NAME`) the pass reports its outcome: FAILED (exit 1) when a move
//! failed, WORKED when one moved, NOOP otherwise.

use std::fs;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::usage;
use crate::clock::DAY;
use agent_core::paths::base_name;

/// How deep the stale-dir scan follows links and subdirs, so a link loop ends.
const MAX_DEPTH: usize = 16; // limit(size): a link loop ends here

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("archive") => archive(&args[1..]),
        Some(v) => usage(&format!("plans: unknown verb '{v}'")),
        None => usage("plans: no verb"),
    }
}

/// A `*_DAYS` setting: its env value, a whole number, else `default`.
fn days(var: &str, default: u64) -> Result<u64, String> {
    match std::env::var(var) {
        Err(_) => Ok(default),
        Ok(v) => v
            .parse()
            .map_err(|_| format!("archive-plans: {var} must be a whole number")),
    }
}

fn archive(args: &[String]) -> i32 {
    let mut yes = false;
    for a in args {
        match a.as_str() {
            "-y" | "--yes" => yes = true,
            "-h" | "--help" => {
                println!("Usage: agent-core plans archive [--yes]\n  STALE_DAYS (60) and LIVE_DAYS (14) override via env");
                return 0;
            }
            _ => return usage(&format!("plans archive: unknown argument '{a}'")),
        }
    }
    let (stale, live) = match (days("STALE_DAYS", 60), days("LIVE_DAYS", 14)) {
        (Ok(s), Ok(l)) => (s, l),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let root = match agent_core::store_write_dir!("plans") {
        Ok(d) => d,
        Err(e) => {
            eprintln!("archive-plans: {e}");
            return 1;
        }
    };
    if !root.is_dir() {
        println!("no plans dir: {}", root.display());
        return 0;
    }
    let mut j = Janitor::new(root, if yes { None } else { Some(Box::new(ask_tty)) });
    if let Err(e) = fs::create_dir_all(&j.archive) {
        eprintln!("archive-plans: {}: {e}", j.archive.display());
        return 1;
    }
    j.stale_dirs(stale);
    j.finished_live(live);
    j.loose();
    j.dotfiles();
    let idle = j.idle(live);
    println!("=== done ===");
    report(j.archived, j.failed, idle)
}

/// The run's verdict, recorded as an outcome when a runner (AGENTCTL_NAME) ran it; exit 1 when a
/// move failed.
fn report(archived: usize, failed: usize, idle: usize) -> i32 {
    let words =
        format!("archived {archived}, {failed} moves failed, {idle} idle open plans listed");
    let verdict = match (failed, archived) {
        (0, 0) => "NOOP",
        (0, _) => "WORKED",
        _ => "FAILED",
    };
    let env = crate::proof::Env::from_env();
    if !env.name.is_empty() {
        crate::proof::outcome(&env, &env.name.clone(), verdict, &words, &[]);
    }
    i32::from(verdict == "FAILED")
}

/// Asks on stderr and reads stdin: `y` or `Y` agrees.
fn ask_tty(q: &str) -> bool {
    eprint!("{q} [y/N] ");
    let mut ans = String::new();
    let _ = std::io::stdin().lock().read_line(&mut ans);
    matches!(ans.trim_end_matches('\n'), "y" | "Y")
}

type Ask = Box<dyn FnMut(&str) -> bool>;

struct Janitor {
    root: PathBuf,
    archive: PathBuf,
    live: PathBuf,
    now: SystemTime,
    /// None: `--yes`, every move goes ahead.
    ask: Option<Ask>,
    archived: usize,
    failed: usize,
}

impl Janitor {
    fn new(root: PathBuf, ask: Option<Ask>) -> Janitor {
        Janitor {
            archive: root.join("_archive"),
            live: root.join("_live"),
            root,
            now: SystemTime::now(),
            ask,
            archived: 0,
            failed: 0,
        }
    }
}

/// The entries of `dir`, sorted by name; none when it cannot be read.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn is_md(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "md")
}

fn exists_or_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// `ln -sfn target link`.
fn relink(link: &Path, target: &str) -> std::io::Result<()> {
    let _ = fs::remove_file(link);
    std::os::unix::fs::symlink(target, link)
}

/// The link's target as written, or None when `p` is no link.
fn link_of(p: &Path) -> Option<String> {
    fs::read_link(p)
        .ok()
        .map(|t| t.to_string_lossy().into_owned())
}

/// The newest mtime of a `*.md` file under `dir`, links followed (`find -L`).
fn newest_md(dir: &Path, depth: usize) -> Option<SystemTime> {
    if depth > MAX_DEPTH {
        return None;
    }
    entries(dir)
        .into_iter()
        .filter_map(|p| {
            let m = fs::metadata(&p).ok()?;
            if m.is_dir() {
                newest_md(&p, depth + 1)
            } else if m.is_file() && is_md(&p) {
                m.modified().ok()
            } else {
                None
            }
        })
        .max()
}

/// Each link under `dir` (not followed), recursively.
fn links_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for p in entries(dir) {
        match fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => out.push(p),
            Ok(m) if m.is_dir() => links_under(&p, out),
            _ => {}
        }
    }
}

impl Janitor {
    fn confirm(&mut self, q: &str) -> bool {
        self.ask.as_mut().is_none_or(|ask| ask(q))
    }

    /// Whole days since `t`, as `find -mtime` counts them.
    fn age(&self, t: SystemTime) -> u64 {
        self.now
            .duration_since(t)
            .map_or(0, |d| d.as_secs() / DAY as u64)
    }

    fn mtime_age(&self, p: &Path) -> Option<u64> {
        let t = fs::symlink_metadata(p).ok()?.modified().ok()?;
        Some(self.age(t))
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "moves a plan file or its link into the archive"
    )]
    fn moved(&mut self, from: &Path, to: &Path) -> bool {
        match fs::rename(from, to) {
            Ok(()) => {
                self.archived += 1;
                true
            }
            Err(e) => {
                eprintln!("  mv {} {}: {e}", from.display(), to.display());
                self.failed += 1;
                false
            }
        }
    }

    /// Step 1: project dirs untouched more than `stale` days. `_archive` and `_live` (`_*`) never
    /// move, and `.dotfiles` merges in step 4.
    fn stale_dirs(&mut self, stale: u64) {
        println!(
            "=== scanning {} for subdirs untouched > {stale}d ===",
            self.root.display()
        );
        for d in entries(&self.root) {
            let name = base_name(&d);
            if name.starts_with(['_', '.']) || !fs::metadata(&d).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            match newest_md(&d, 0) {
                None => println!("  {name}: (empty / no .md) -> archive candidate"),
                Some(t) => {
                    let age = self.age(t);
                    if age > stale {
                        println!("  {name}: newest .md is {age}d old -> archive candidate");
                    } else {
                        println!("  {name}: newest .md is {age}d old, keep");
                        continue;
                    }
                }
            }
            let dest = self.archive.join(&name);
            if exists_or_link(&dest) {
                println!("    _archive/{name} exists, left as is");
                continue;
            }
            if !self.confirm(&format!("    move {name} -> _archive/{name} ?"))
                || !self.moved(&d, &dest)
            {
                continue;
            }
            // One level deeper now, so each relative link into _live gains a ../ to still reach the store.
            let mut links = Vec::new();
            links_under(&dest, &mut links);
            for l in links {
                if let Some(t) = link_of(&l).filter(|t| t.starts_with("../_live/")) {
                    let _ = relink(&l, &format!("../{t}"));
                }
            }
        }
    }

    /// Step 2: finished plans in `_live` untouched more than `live` days, with their links.
    fn finished_live(&mut self, live: u64) {
        if !self.live.is_dir() {
            return;
        }
        println!("=== scanning _live for finished plans untouched more than {live}d ===");
        let all = entries(&self.live);
        // The aliases are read once: one glob of _live per plan was quadratic over ~11,700 entries.
        let aliases: Vec<(PathBuf, String)> = all
            .iter()
            .filter_map(|a| link_of(a).map(|t| (a.clone(), t)))
            .collect();
        let plans: Vec<PathBuf> = all
            .into_iter()
            .filter(|f| {
                is_md(f)
                    && fs::symlink_metadata(f).is_ok_and(|m| m.is_file())
                    && self.mtime_age(f).is_some_and(|a| a > live)
            })
            .collect();
        let dest_dir = self.archive.join("_live");
        for f in plans {
            if left(&f).as_deref() != Some("0") {
                continue;
            }
            let name = base_name(&f);
            let dest = dest_dir.join(&name);
            if exists_or_link(&dest) {
                println!("  _archive/_live/{name} exists, left as is");
                continue;
            }
            if !self.confirm(&format!("  move _live/{name} -> _archive/_live/ ?")) {
                continue;
            }
            let _ = fs::create_dir_all(&dest_dir);
            if !self.moved(&f, &dest) {
                continue;
            }
            println!("  archived _live/{name}");
            self.follow_links(&name, &dest_dir, &aliases);
        }
    }

    /// The links to a plan `name` just moved into `dest_dir` (`_archive/_live`): a project dir's link
    /// goes, an archived dir's is re-pointed, and an alias in `_live` moves along with it.
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a plan file or its link into the archive"
    )]
    fn follow_links(&self, name: &str, dest_dir: &Path, aliases: &[(PathBuf, String)]) {
        // Links match by exact target, never a pattern, so a name's glob characters match only themselves.
        for d in entries(&self.root) {
            let l = d.join(name);
            if link_of(&l).as_deref() == Some(&format!("../_live/{name}")) {
                let _ = fs::remove_file(&l);
            }
        }
        for d in entries(&self.archive) {
            let l = d.join(name);
            if link_of(&l).as_deref() == Some(&format!("../../_live/{name}")) {
                let _ = relink(&l, &format!("../_live/{name}"));
            }
        }
        let full = self.live.join(name).to_string_lossy().into_owned();
        for (a, to) in aliases {
            if to != name && *to != full {
                continue;
            }
            let there = dest_dir.join(base_name(a));
            if exists_or_link(&there) {
                // Its name is taken there: it stays, still reaching the plan.
                let _ = relink(a, &format!("../_archive/_live/{name}"));
            } else if fs::rename(a, &there).is_ok() {
                let _ = relink(&there, name);
            }
        }
    }

    /// Step 3: loose `*.md` at the root go to `_archive/_root/`.
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a plan file or its link into the archive"
    )]
    fn loose(&mut self) {
        let loose: Vec<PathBuf> = entries(&self.root)
            .into_iter()
            .filter(|p| is_md(p) && !base_name(p).starts_with('.'))
            .collect();
        if loose.is_empty() {
            return;
        }
        println!("=== loose .md files at root ===");
        for p in &loose {
            println!("  {}", p.display());
        }
        if self.confirm("  move all -> _archive/_root/ ?") {
            let to = self.archive.join("_root");
            let _ = fs::create_dir_all(&to);
            for p in loose {
                let _ = fs::rename(&p, to.join(base_name(&p)));
            }
        }
    }

    /// Step 4: a `.dotfiles/` dir merges into `dotfiles/`.
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a plan file or its link into the archive"
    )]
    fn dotfiles(&mut self) {
        let from = self.root.join(".dotfiles");
        if !from.is_dir() {
            return;
        }
        println!("=== merge .dotfiles/ into dotfiles/ ===");
        if !self.confirm("  move .dotfiles/* into dotfiles/ ?") {
            return;
        }
        let to = self.root.join("dotfiles");
        let _ = fs::create_dir_all(&to);
        for p in entries(&from) {
            let n = base_name(&p);
            if !n.starts_with('.') {
                let _ = fs::rename(&p, to.join(n));
            }
        }
        let _ = fs::remove_dir(&from);
    }

    /// Step 5: plans outside `_archive` with a phase open and untouched more than `live` days: listed.
    fn idle(&self, live: u64) -> usize {
        println!("=== open plans untouched more than {live}d (tick, mark [-] with a row, or supersede) ===");
        let mut files = Vec::new();
        self.plan_files(&self.root, &mut files);
        files.sort();
        let mut idle = 0;
        for f in files {
            let Some(age) = self.mtime_age(&f).filter(|a| *a > live) else {
                continue;
            };
            let has_phases =
                fs::read_to_string(&f).is_ok_and(|t| t.lines().any(|l| l.starts_with("## Phases")));
            let Some(n) = left(&f).filter(|n| has_phases && n != "-" && n != "0") else {
                continue;
            };
            idle += 1;
            let rel = f.strip_prefix(&self.root).unwrap_or(&f);
            println!("  {age}d  {n} open  {}", rel.display());
        }
        println!("  idle plans: {idle}");
        idle
    }

    /// Every regular `*.md` under `dir`, `_archive` pruned, links not followed.
    fn plan_files(&self, dir: &Path, out: &mut Vec<PathBuf>) {
        for p in entries(dir) {
            match fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() && p != self.archive => self.plan_files(&p, out),
                Ok(m) if m.is_file() && is_md(&p) => out.push(p),
                _ => {}
            }
        }
    }
}

/// The phases not done yet ("0" once all are, and for a superseded plan), or "-" with
/// no checklist.
fn left(f: &Path) -> Option<String> {
    let [done, total, _] = crate::plans::counts(f.to_str()?);
    Some(match (done.parse::<usize>(), total.parse::<usize>()) {
        (Ok(d), Ok(t)) => t.saturating_sub(d).to_string(),
        _ => "-".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    fn janitor(root: &Path) -> Janitor {
        Janitor::new(root.to_path_buf(), None)
    }

    fn old(p: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * DAY as u64);
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    fn plan(p: &Path, checklist: &str, days: u64) {
        fs::write(p, format!("# p\n\n## Phases\n\n{checklist}\n")).unwrap();
        old(p, days);
    }

    #[test]
    fn a_stale_project_moves_with_its_links_and_a_fresh_one_stays() {
        let s = crate::test_util::Scratch::new("plans-archive-stale");
        let r = &s.0;
        for d in ["_live", "old", "fresh"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        fs::write(r.join("_live/old.md"), "old").unwrap();
        old(&r.join("_live/old.md"), 400);
        fs::write(r.join("_live/fresh.md"), "fresh").unwrap();
        symlink("../_live/old.md", r.join("old/old.md")).unwrap();
        symlink("../_live/fresh.md", r.join("fresh/fresh.md")).unwrap();
        let mut j = janitor(r);
        fs::create_dir_all(&j.archive).unwrap();
        j.stale_dirs(60);
        assert_eq!(
            link_of(&r.join("_archive/old/old.md")).as_deref(),
            Some("../../_live/old.md")
        );
        assert_eq!(
            fs::read_to_string(r.join("_archive/old/old.md")).unwrap(),
            "old"
        );
        assert!(r.join("fresh/fresh.md").is_file(), "its age is its plan's");
        assert!(r.join("_live/old.md").is_file() && !r.join("_archive/_live").exists());
        assert_eq!((j.archived, j.failed), (1, 0));
    }

    #[test]
    fn a_finished_live_plan_moves_with_its_links_and_an_open_or_young_one_stays() {
        let s = crate::test_util::Scratch::new("plans-archive-live");
        let r = &s.0;
        for d in ["_live", "proj", "_unscoped", "_archive/gone"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        plan(&r.join("_live/done.md"), "- [x] P1 ship it (#1)", 400);
        plan(&r.join("_live/open.md"), "- [ ] P1 ship it", 400);
        plan(&r.join("_live/young.md"), "- [x] P1 ship it (#1)", 3);
        symlink("../_live/done.md", r.join("proj/done.md")).unwrap();
        symlink("../_live/done.md", r.join("_unscoped/done.md")).unwrap();
        symlink("../_live/open.md", r.join("proj/open.md")).unwrap();
        symlink("../../_live/done.md", r.join("_archive/gone/done.md")).unwrap();
        symlink("done.md", r.join("_live/alias.md")).unwrap();
        let mut j = janitor(r);
        j.finished_live(14);
        assert!(r.join("_archive/_live/done.md").is_file() && !r.join("_live/done.md").exists());
        assert!(r.join("_live/open.md").is_file() && r.join("_live/young.md").is_file());
        assert!(!exists_or_link(&r.join("proj/done.md")) && r.join("proj/open.md").is_file());
        assert!(!exists_or_link(&r.join("_unscoped/done.md")));
        assert_eq!(
            link_of(&r.join("_archive/gone/done.md")).as_deref(),
            Some("../_live/done.md")
        );
        assert!(r.join("_archive/gone/done.md").is_file());
        assert!(!exists_or_link(&r.join("_live/alias.md")));
        assert_eq!(
            link_of(&r.join("_archive/_live/alias.md")).as_deref(),
            Some("done.md")
        );
        assert!(r.join("_archive/_live/alias.md").is_file());
    }

    #[test]
    fn a_taken_name_is_left_in_place_and_a_glob_name_matches_only_itself() {
        let s = crate::test_util::Scratch::new("plans-archive-taken");
        let r = &s.0;
        for d in ["_live", "proj", "_archive/_live"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        plan(&r.join("_live/taken.md"), "- [x] P1 a (#1)", 400);
        fs::write(r.join("_archive/_live/taken.md"), "other").unwrap();
        plan(&r.join("_live/p[1].md"), "- [x] P1 a (#1)", 400);
        fs::write(r.join("_live/p1.md"), "fresh").unwrap();
        symlink("../_live/p[1].md", r.join("proj/p[1].md")).unwrap();
        symlink("../_live/p1.md", r.join("proj/p1.md")).unwrap();
        symlink("p[1].md", r.join("_live/alias.md")).unwrap();
        fs::write(r.join("_archive/_live/alias.md"), "other").unwrap();
        let mut j = janitor(r);
        j.finished_live(14);
        assert!(r.join("_live/taken.md").is_file());
        assert_eq!(
            fs::read_to_string(r.join("_archive/_live/taken.md")).unwrap(),
            "other"
        );
        assert!(!exists_or_link(&r.join("proj/p[1].md")) && r.join("proj/p1.md").is_file());
        assert_eq!(
            link_of(&r.join("_live/alias.md")).as_deref(),
            Some("../_archive/_live/p[1].md")
        );
        assert!(r.join("_live/alias.md").is_file());
    }

    #[test]
    fn only_an_old_open_plan_outside_the_archive_is_idle() {
        let s = crate::test_util::Scratch::new("plans-archive-idle");
        let r = &s.0;
        for d in ["_live", "_unscoped", "_archive/gone"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        plan(&r.join("_live/open.md"), "- [ ] P1 a", 400);
        plan(&r.join("_live/done.md"), "- [x] P1 a (#1)", 400);
        plan(&r.join("_live/young.md"), "- [ ] P1 a", 3);
        plan(
            &r.join("_unscoped/loose.md"),
            "- [x] P1 a (#1)\n- [ ] P2 b",
            400,
        );
        plan(&r.join("_archive/gone/shelved.md"), "- [ ] P1 a", 400);
        plan(&r.join("_unscoped/bare.md"), "nothing yet", 400);
        fs::write(
            r.join("_unscoped/moved.md"),
            "# moved\n\nSuperseded by other.md\n\n## Phases\n\n- [ ] P1 a\n",
        )
        .unwrap();
        old(&r.join("_unscoped/moved.md"), 400);
        assert_eq!(janitor(r).idle(14), 2, "open.md and loose.md");
    }
}
