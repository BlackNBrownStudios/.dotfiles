//! `link` and `plans-store`: every account shares the main `~/.claude` setup, opens on its prompt
//! (first-run done), and `~/.claude/plans` is a link to `_live` in the plans store.

use super::accounts::Ctx;
use crate::deploy::{is_link, present};
use fleet_base::clock;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// What every account shares with the main one. Everything else (`.claude.json`, stats, other
/// runtime dirs) stays per account. `sessions/` is the machine's live-session registry (`<pid>.json`,
/// read by agent-panel, ListAgents and the fleet tools), so a split copy hides every session on the
/// other account.
const SHARED: [&str; 16] = [
    "settings.json",
    "settings.local.json",
    "CLAUDE.md",
    "PERSONAS.md",
    "commands",
    "hooks",
    "skills",
    "agents",
    "plugins",
    "output-styles",
    "themes",
    "docs",
    "mcp-profiles",
    "projects",
    "plans",
    "sessions",
];

/// Shared dirs keyed by pid: an account's own copy is merged into main, not parked, since its files
/// belong to sessions running right now and pids cannot collide.
const MERGE: [&str; 1] = ["sessions"];

/// `readlink -f`: every link followed; the last part may be missing.
pub fn readlink_f(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = p.canonicalize() {
        return Some(c);
    }
    let mut p = p.to_path_buf();
    for _ in 0..40 {
        // mechanism: the kernel's own link-hop limit (MAXSYMLINKS)
        match fs::read_link(&p) {
            Ok(t) => p = p.parent().map_or(t.clone(), |d| d.join(&t)),
            Err(_) => break,
        }
    }
    Some(p.parent()?.canonicalize().ok()?.join(p.file_name()?))
}

/// `ln -sfn target at`: the link replaces whatever non-dir is at `at`.
pub(crate) fn link_over(target: &Path, at: &Path) -> std::io::Result<()> {
    if is_link(at) || at.is_file() {
        fs::remove_file(at)?;
    }
    symlink(target, at)
}

/// `a -nt b`: a is newer, or a exists and b does not.
fn newer(a: &Path, b: &Path) -> bool {
    let m = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    match (m(a), m(b)) {
        (Some(x), Some(y)) => x > y,
        (Some(_), None) => true,
        _ => false,
    }
}

/// `cp -pR src into/`: a link copied as a link, a dir recursively, every file and dir with its
/// mode and modified time.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return link_over(&fs::read_link(src)?, dst);
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
        fs::set_permissions(dst, meta.permissions())?;
    } else {
        fs::copy(src, dst)?;
    }
    let t = fs::FileTimes::new()
        .set_modified(meta.modified()?)
        .set_accessed(meta.accessed()?);
    fs::File::open(dst)?.set_times(t)
}

/// `plans-store [--init]`: Claude Code writes plans to `~/.claude/plans`; the one store is `_live`
/// in the plans store, which store-sync versions and carries to peers, and `~/.claude/plans` is a
/// link to it. A project's entry in `<plans store>/<project>/` is a relative link `../_live/<name>`
/// (stop_hook/plans.rs), so it resolves in every clone. A machine links only once `_live` exists,
/// which on a peer means git brought it; the first machine passes `--init`. Two machines each
/// creating `_live` would collide on every plan name in the merge. Exit 1 when it cannot.
pub fn plans_store(c: &Ctx, init: bool) -> i32 {
    let root = agent_core::store::path("plans");
    let live = root.join("_live");
    let main = c.main_dir.join("plans");
    if fs::read_link(&main).ok().as_deref() != Some(live.as_path()) {
        if !live.is_dir() && !init {
            return 0;
        }
        if let Err(msg) = link_live(&root, &live, &main) {
            eprintln!("claude-acct: {msg}");
            return 1;
        }
    }
    project_twins(&root, &live);
    0
}

/// Make `_live` when it is missing (from main's own dir when it has one), merge what main held into
/// it, park main's old dir, and link main to it.
#[allow(
    clippy::disallowed_methods,
    reason = "moves an account dir or entry aside or into the live store"
)]
fn link_live(root: &Path, live: &Path, main: &Path) -> Result<(), String> {
    if !live.is_dir() {
        let made = if main.is_dir() && !is_link(main) {
            fs::create_dir_all(root).and_then(|_| fs::rename(main, live))
        } else {
            fs::create_dir_all(live)
        };
        made.map_err(|e| format!("{}: {e}", live.display()))?;
    }
    // Still here: a peer's own plans dir, or the old link to the store's top level
    // (setup_ai_memory made it), whose top-level plans were the store. Each joins _live: a name
    // _live lacks, or a newer copy.
    for e in merge_entries(main) {
        let n = live.join(e.file_name().unwrap_or_default());
        if (!n.exists() || newer(&e, &n)) && copy_tree(&e, &n).is_err() {
            return Err(format!(
                "cannot copy {} into {}",
                e.display(),
                live.display()
            ));
        }
    }
    park_plans(main, live)?;
    if main.exists() && !is_link(main) {
        return Err(format!("{} is not a dir, left as is", main.display()));
    }
    fs::create_dir_all(main.parent().unwrap_or(Path::new("/")))
        .and_then(|_| link_over(live, main))
        .map_err(|e| format!("{}: {e}", main.display()))
}

/// Main's own plans dir, merged into `_live` already, moves aside to `<dir>.pre-live-<day>`.
#[allow(
    clippy::disallowed_methods,
    reason = "moves an account dir or entry aside or into the live store"
)]
fn park_plans(main: &Path, live: &Path) -> Result<(), String> {
    if !main.is_dir() || is_link(main) {
        return Ok(());
    }
    let mut parked = PathBuf::from(format!(
        "{}.pre-live-{}",
        main.display(),
        clock::local_day(clock::now())
    ));
    if parked.exists() {
        parked = PathBuf::from(format!("{}.{}", parked.display(), std::process::id()));
    }
    fs::rename(main, &parked).map_err(|e| format!("{}: {e}", main.display()))?;
    eprintln!(
        "claude-acct: merged {} into {}, the old dir is {}",
        main.display(),
        live.display(),
        parked.display()
    );
    Ok(())
}

/// What joins `_live` from `main`: a linked dir's top-level `*.md`, or every entry of a real dir,
/// dot files too.
fn merge_entries(main: &Path) -> Vec<PathBuf> {
    if !main.is_dir() {
        return Vec::new();
    }
    let linked = is_link(main);
    let mut ents: Vec<PathBuf> = fs::read_dir(main)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let keep = if linked {
                !name.starts_with('.') && name.ends_with(".md")
            } else {
                !name.starts_with("..")
            };
            keep.then(|| main.join(name))
        })
        .collect();
    ents.sort();
    ents
}

/// A project's own copy of a `_live` plan becomes the link; a newer copy is the one kept, the older
/// text stays in the store's git. The reserved project keys (`_unscoped`, `_runner`) are projects
/// too; only the store and the archive are skipped (ar-3294: 25 `_unscoped` twins).
fn project_twins(root: &Path, live: &Path) {
    let dirs = fs::read_dir(root).into_iter().flatten().filter_map(|e| {
        let e = e.ok()?;
        let name = e.file_name();
        let skip = name == "_live" || name == "_archive";
        (!skip && e.file_type().ok()?.is_dir()).then(|| e.path())
    });
    for d in dirs {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let f = e.path();
            let name = e.file_name();
            if !e.file_type().is_ok_and(|t| t.is_file()) || !name.to_string_lossy().ends_with(".md")
            {
                continue;
            }
            let l = live.join(&name);
            if !l.is_file() || is_link(&l) {
                continue;
            }
            if newer(&f, &l) && copy_tree(&f, &l).is_err() {
                continue;
            }
            let _ = link_over(&Path::new("../_live").join(&name), &f);
        }
    }
}

/// Mark Claude Code's first-run screens done for the account at `dir` (empty: main,
/// `~/.claude.json`), so a session nobody watches (a fleet worker on a pushed setup token) opens on
/// its prompt, not the theme picker. Sets `hasCompletedOnboarding` and touches no other key: never a
/// token, oauthAccount or folder trust. A file that is not JSON is left alone.
pub fn first_run_done(c: &Ctx, name: &str, dir: &str) {
    let f = if dir.is_empty() {
        c.home.join(".claude.json")
    } else {
        if !Path::new(dir).is_dir() {
            return;
        }
        Path::new(dir).join(".claude.json")
    };
    // Write through a symlinked config, never over the link; an empty file is a config not made yet.
    let Some(f) = readlink_f(&f) else { return };
    let Some(text) = fleet_store::store::read_back(&f) else {
        return;
    };
    if text.is_empty() {
        agent_core::files::report_write(&f, fs::write(&f, "{\"hasCompletedOnboarding\": true}\n"));
        return;
    }
    let done = fleet_base::json::parse(&text).is_some_and(|v| match v {
        fleet_base::json::Value::Obj(kv) => kv
            .iter()
            .rev()
            .find(|(k, _)| k == "hasCompletedOnboarding")
            .is_some_and(|(_, v)| *v == fleet_base::json::Value::Bool(true)),
        _ => false,
    });
    if done {
        return;
    }
    let Some(new) = fleet_base::json::set_top_key(&text, "hasCompletedOnboarding", "true") else {
        eprintln!(
            "claude-acct: {name}: {} is not JSON, first-run left as is",
            f.display()
        );
        return;
    };
    agent_core::files::report_write(&f, agent_core::files::replace_private(&f, new.as_bytes()));
}

/// `link`: the plans store first (so the accounts below share the linked store), then per account
/// first-run done and a link to each SHARED entry of main.
pub fn link(c: &Ctx) {
    plans_store(c, false);
    for (name, dir) in c.accounts() {
        first_run_done(c, &name, &dir);
    }
    share_all(c);
}

/// Each account's link to each SHARED entry of main. Run again whenever main's entry moves to
/// another file: an account links one hop to the file main resolved to then, so it stays there.
/// The count of entries it could not share, each named on stderr.
pub fn share_all(c: &Ctx) -> usize {
    let day = clock::local_day(clock::now());
    let mut failed = 0;
    for (name, dir) in c.accounts() {
        if dir.is_empty() || !Path::new(&dir).is_dir() {
            continue;
        }
        for e in SHARED {
            failed += usize::from(!share(c, &name, Path::new(&dir), e, &day));
        }
    }
    failed
}

/// Rewrite `old`, the file a SHARED entry resolved to before a relink, with its own bytes and
/// mode: a new inode, the same content. Claude Code watches the file its settings link resolved
/// to at start, never the link, and a link swap sends that file no event, so each running session
/// keeps what it last read there. On 2026-12-30 the pull turned the old target into the hook-less
/// core before the relink, and every window outside a dotfiles worktree ran no Stop hook until
/// restarted (ar-12459). The replaced inode makes each watcher re-read through its moved link.
/// False when `old` is not a regular file (nothing to wake) or could not be rewritten.
pub fn wake_watchers(old: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::symlink_metadata(old) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    fs::read(old)
        .and_then(|b| agent_core::files::replace_mode(old, &b, meta.permissions().mode() & 0o7777))
        .is_ok()
}

/// The SHARED entries of main (the links every account home follows) that a repair of `path`
/// (under `$HOME`) may move: itself, or all of them when `path` is main.
pub fn shared_at(path: &str) -> Vec<String> {
    SHARED
        .iter()
        .map(|e| format!(".claude/{e}"))
        .filter(|e| path == ".claude" || e == path)
        .collect()
}

/// Link the account's `e` to main's: one hop to the real file, an entry in MERGE merged into
/// main's first, and whatever the account already had parked. False when the account's entry
/// is not left on main's.
#[allow(
    clippy::disallowed_methods,
    reason = "moves an account dir or entry aside or into the live store"
)]
fn share(c: &Ctx, name: &str, dir: &Path, e: &str, day: &str) -> bool {
    let from = c.main_dir.join(e);
    if !from.exists() {
        return true;
    }
    // One hop to the real file: Claude Code follows a single symlink and renames a temp file over
    // its target, so linking to a stow link would replace that link.
    let Some(src) = readlink_f(&from) else {
        return true;
    };
    let dst = dir.join(e);
    if is_link(&dst) && readlink_f(&dst).as_deref() == Some(src.as_path()) {
        // Already shares main's entry; repoint a two-hop link at the real file.
        if fs::read_link(&dst).ok().as_deref() != Some(src.as_path()) {
            if let Err(err) = link_over(&src, &dst) {
                eprintln!(
                    "claude-acct: {name}: cannot repoint {}: {err}",
                    dst.display()
                );
            }
        }
        return true;
    }
    if MERGE.contains(&e) && dst.is_dir() && !is_link(&dst) {
        for k in fs::read_dir(&dst).into_iter().flatten().flatten() {
            let to = src.join(k.file_name());
            if !present(&to) {
                let _ = fs::rename(k.path(), to);
            }
        }
        let _ = fs::remove_dir(&dst); // anything left (a name clash) is parked below
    }
    if present(&dst) && !park(name, dir, e, day) {
        return false;
    }
    if let Err(err) = symlink(&src, &dst) {
        eprintln!("claude-acct: {name}: cannot link {}: {err}", dst.display());
        return false;
    }
    true
}

/// Never delete what an account already had: move its `e` to `.pre-share-<day>/` for a manual
/// merge. False when it could not.
#[allow(
    clippy::disallowed_methods,
    reason = "moves an account dir or entry aside or into the live store"
)]
fn park(name: &str, dir: &Path, e: &str, day: &str) -> bool {
    let mut bk = dir.join(format!(".pre-share-{day}"));
    let _ = fs::create_dir_all(&bk);
    if bk.join(e).exists() {
        bk = bk.join(std::process::id().to_string());
        let _ = fs::create_dir_all(&bk);
    }
    if let Err(err) = fs::rename(dir.join(e), bk.join(e)) {
        eprintln!(
            "claude-acct: {name}: cannot move {e} to {}/: {err}",
            bk.display()
        );
        return false;
    }
    eprintln!(
        "claude-acct: {name}: moved existing {e} to {}/",
        bk.display()
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn ctx(root: &Path) -> Ctx {
        Ctx {
            home: root.join("h"),
            main_dir: root.join("h/.claude"),
            accounts_file: root.join("accounts"),
            token_dir: root.join("tokens"),
            local: root.join(".local"),
        }
    }

    #[test]
    fn first_run_sets_the_one_key_and_keeps_the_rest() {
        let s = Scratch::new("first-run");
        let c = ctx(&s.0);
        let f = c.home.join(".claude.json");
        write(
            &f,
            "{\"n\": 1.50,\n  \"o\": {\"hasCompletedOnboarding\": false}}\n",
        );
        first_run_done(&c, "main", "");
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            "{\"n\": 1.50,\n  \"o\": {\"hasCompletedOnboarding\": false}, \"hasCompletedOnboarding\": true}\n"
        );
        let stamp = fs::metadata(&f).unwrap().modified().unwrap();
        first_run_done(&c, "main", "");
        assert_eq!(
            fs::metadata(&f).unwrap().modified().unwrap(),
            stamp,
            "done: no write"
        );
        write(&f, "not json");
        first_run_done(&c, "main", "");
        assert_eq!(fs::read_to_string(&f).unwrap(), "not json");
        fs::write(&f, "").unwrap();
        first_run_done(&c, "main", "");
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            "{\"hasCompletedOnboarding\": true}\n"
        );
        first_run_done(&c, "gone", &s.0.join("no-such-dir").to_string_lossy());
        assert!(
            !s.0.join("no-such-dir").exists(),
            "an account dir is never made"
        );
    }

    #[test]
    fn first_run_writes_through_a_symlinked_config() {
        let s = Scratch::new("first-run-link");
        let c = ctx(&s.0);
        let real = s.0.join("real.json");
        write(&real, "{\"numStartups\":1}\n");
        fs::create_dir_all(&c.home).unwrap();
        symlink(&real, c.home.join(".claude.json")).unwrap();
        first_run_done(&c, "main", "");
        assert!(is_link(c.home.join(".claude.json")));
        let v = fleet_base::json::parse(&fs::read_to_string(&real).unwrap()).unwrap();
        assert_eq!(
            v.get("hasCompletedOnboarding"),
            Some(&fleet_base::json::Value::Bool(true))
        );
        assert_eq!(
            v.get("numStartups"),
            Some(&fleet_base::json::Value::Num(1.0))
        );
    }

    #[test]
    fn link_shares_one_hop_merges_sessions_and_parks_the_rest() {
        let s = Scratch::new("link");
        let c = ctx(&s.0);
        let alt = s.0.join("h/.claude-alt");
        write(
            &c.accounts_file,
            &format!("main -\nalt {}\n", alt.display()),
        );
        write(&s.0.join("real-settings.json"), "{}");
        fs::create_dir_all(&c.main_dir).unwrap();
        symlink(
            s.0.join("real-settings.json"),
            c.main_dir.join("settings.json"),
        )
        .unwrap();
        write(&c.main_dir.join("sessions/1.json"), "main");
        write(&alt.join("sessions/2.json"), "alt");
        write(&alt.join("sessions/1.json"), "clash");
        write(&alt.join("CLAUDE.md"), "its own");
        write(&c.main_dir.join("CLAUDE.md"), "main's");
        link(&c);
        let read = |p: PathBuf| fs::read_to_string(p).unwrap();
        let mtime = |p: PathBuf| fs::symlink_metadata(p).unwrap().modified().unwrap();
        assert_eq!(
            fs::read_link(alt.join("settings.json")).unwrap(),
            s.0.join("real-settings.json"),
            "one hop to the real file"
        );
        assert_eq!(
            fs::read_link(alt.join("sessions")).unwrap(),
            c.main_dir.join("sessions")
        );
        assert_eq!(read(c.main_dir.join("sessions/2.json")), "alt");
        assert_eq!(read(c.main_dir.join("sessions/1.json")), "main");
        let bk = alt.join(format!(".pre-share-{}", clock::local_day(clock::now())));
        assert_eq!(read(bk.join("CLAUDE.md")), "its own");
        assert_eq!(read(bk.join("sessions/1.json")), "clash");
        assert!(
            !alt.join("hooks").exists(),
            "main has none, so nothing links"
        );
        // a rerun changes nothing
        let stamp = mtime(alt.join("CLAUDE.md"));
        link(&c);
        assert_eq!(mtime(alt.join("CLAUDE.md")), stamp);
    }

    #[test]
    fn link_repoints_a_two_hop_link_in_place_parks_a_link_elsewhere_and_marks_first_run() {
        let s = Scratch::new("link-hops");
        let c = ctx(&s.0);
        let alt = s.0.join("h/.claude-alt");
        write(
            &c.accounts_file,
            &format!("main -\nalt {}\n", alt.display()),
        );
        write(&s.0.join("real-settings.json"), "{}");
        write(&s.0.join("elsewhere/200.json"), "alt");
        fs::create_dir_all(c.main_dir.join("sessions")).unwrap();
        fs::create_dir_all(&alt).unwrap();
        symlink(
            s.0.join("real-settings.json"),
            c.main_dir.join("settings.json"),
        )
        .unwrap();
        // the old two-hop link, and an account's own link to somewhere else
        symlink(c.main_dir.join("settings.json"), alt.join("settings.json")).unwrap();
        symlink(s.0.join("elsewhere"), alt.join("sessions")).unwrap();
        link(&c);
        assert_eq!(
            fs::read_link(alt.join("settings.json")).unwrap(),
            s.0.join("real-settings.json")
        );
        assert_eq!(
            fs::read_link(alt.join("sessions")).unwrap(),
            c.main_dir.join("sessions")
        );
        let bk = alt.join(format!(".pre-share-{}", clock::local_day(clock::now())));
        assert_eq!(
            fs::read_link(bk.join("sessions")).unwrap(),
            s.0.join("elsewhere"),
            "parked, never overwritten"
        );
        assert!(!present(bk.join("settings.json")), "replaced in place");
        // an account with no config yet gets one with first-run done
        assert_eq!(
            fs::read_to_string(alt.join(".claude.json")).unwrap(),
            "{\"hasCompletedOnboarding\": true}\n"
        );
    }

    #[test]
    fn share_all_follows_main_to_its_new_file_and_shares_names_only_shared_entries() {
        let s = Scratch::new("share-moved");
        let c = ctx(&s.0);
        let alt = s.0.join("h/.claude-alt");
        write(
            &c.accounts_file,
            &format!("main -\nalt {}\n", alt.display()),
        );
        write(&s.0.join("core.json"), "core");
        write(&s.0.join("fleet.json"), "fleet");
        fs::create_dir_all(&c.main_dir).unwrap();
        fs::create_dir_all(&alt).unwrap();
        let main = c.main_dir.join("settings.json");
        symlink(s.0.join("core.json"), &main).unwrap();
        share_all(&c);
        // a deploy relinks main's settings to another file
        link_over(&s.0.join("fleet.json"), &main).unwrap();
        share_all(&c);
        assert_eq!(
            fs::read_link(alt.join("settings.json")).unwrap(),
            s.0.join("fleet.json")
        );
        assert!(
            !alt.join(".claude.json").exists(),
            "share_all marks no first run"
        );
        assert_eq!(
            shared_at(".claude/settings.json"),
            [".claude/settings.json"]
        );
        assert_eq!(shared_at(".claude/hooks"), [".claude/hooks"]);
        assert_eq!(shared_at(".claude").len(), SHARED.len());
        assert!(shared_at(".claude/hooks/x.sh").is_empty());
        assert!(shared_at(".claude/fleet/settings.json").is_empty());
        assert!(shared_at(".config/settings.json").is_empty());
    }

    #[test]
    fn wake_watchers_gives_the_old_file_a_new_inode_with_its_bytes_and_mode() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let s = Scratch::new("wake");
        let old = s.0.join("core.json");
        write(&old, "core");
        fs::set_permissions(&old, fs::Permissions::from_mode(0o640)).unwrap();
        let ino = fs::metadata(&old).unwrap().ino();
        assert!(wake_watchers(&old));
        let m = fs::metadata(&old).unwrap();
        assert_ne!(m.ino(), ino, "a watcher on the old inode gets no event");
        assert_eq!(m.permissions().mode() & 0o7777, 0o640);
        assert_eq!(fs::read_to_string(&old).unwrap(), "core");
        assert!(!wake_watchers(&s.0), "a directory has nothing to wake");
        assert!(!wake_watchers(&s.0.join("gone.json")));
    }

    #[test]
    fn link_live_moves_main_in_merges_a_peers_newer_plans_and_takes_a_flat_stores_top_level() {
        let set_old = |p: &Path, secs: u64| {
            fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(
                    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs),
                )
                .unwrap();
        };
        // the first machine (--init): main's own dir becomes _live, and main links to it, once
        let s = Scratch::new("link-live");
        let (root, main) = (s.0.join("store"), s.0.join("h/.claude/plans"));
        let live = root.join("_live");
        write(&main.join("a.md"), "mine");
        write(&main.join("sub/x.md"), "x");
        link_live(&root, &live, &main).unwrap();
        assert_eq!(fs::read_link(&main).unwrap(), live);
        assert_eq!(fs::read_to_string(live.join("a.md")).unwrap(), "mine");
        assert!(live.join("sub").is_dir());
        // a peer: its own plans join _live, the newer copy wins, and its old dir is parked
        let s = Scratch::new("link-live-peer");
        let (root, main) = (s.0.join("store"), s.0.join("h/.claude/plans"));
        let live = root.join("_live");
        for n in ["old.md", "new.md"] {
            write(&live.join(n), "store");
            write(&main.join(n), "local");
        }
        write(&main.join("only.md"), "local");
        set_old(&main.join("old.md"), 1_000);
        set_old(&live.join("new.md"), 1_000);
        link_live(&root, &live, &main).unwrap();
        assert_eq!(fs::read_link(&main).unwrap(), live);
        let read = |n: &str| fs::read_to_string(live.join(n)).unwrap();
        assert_eq!(read("old.md"), "store", "the older local copy loses");
        assert_eq!(read("new.md"), "local", "the newer local copy wins");
        assert_eq!(read("only.md"), "local");
        let parked = PathBuf::from(format!(
            "{}.pre-live-{}",
            main.display(),
            clock::local_day(clock::now())
        ));
        assert_eq!(fs::read_to_string(parked.join("old.md")).unwrap(), "local");
        // the old link to the store's top level: its top-level plans join _live, a project's do not
        let s = Scratch::new("link-live-flat");
        let (root, main) = (s.0.join("store"), s.0.join("h/.claude/plans"));
        let live = root.join("_live");
        write(&root.join("flat.md"), "flat");
        write(&root.join("proj/own.md"), "own");
        fs::create_dir_all(main.parent().unwrap()).unwrap();
        symlink(&root, &main).unwrap();
        link_live(&root, &live, &main).unwrap();
        assert_eq!(fs::read_link(&main).unwrap(), live);
        assert_eq!(fs::read_to_string(live.join("flat.md")).unwrap(), "flat");
        assert!(!live.join("proj").exists() && !live.join("own.md").exists());
    }

    #[test]
    fn project_twins_become_relative_links_keeping_the_newer_text() {
        let s = Scratch::new("twins");
        let root = s.0.join("plans");
        let live = root.join("_live");
        write(&live.join("a.md"), "live a");
        write(&live.join("b.md"), "live b");
        write(&root.join("p/a.md"), "older a");
        write(&root.join("p/c.md"), "no twin");
        write(&root.join("_archive/a.md"), "archived");
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        fs::File::options()
            .write(true)
            .open(root.join("p/a.md"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        write(&root.join("q/b.md"), "newer b");
        write(&live.join("d.md"), "live d");
        write(&root.join("_unscoped/d.md"), "copy d");
        fs::File::options()
            .write(true)
            .open(root.join("_unscoped/d.md"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        project_twins(&root, &live);
        assert_eq!(
            fs::read_link(root.join("p/a.md")).unwrap(),
            Path::new("../_live/a.md")
        );
        assert_eq!(fs::read_to_string(live.join("a.md")).unwrap(), "live a");
        assert_eq!(fs::read_to_string(live.join("b.md")).unwrap(), "newer b");
        assert_eq!(
            fs::read_link(root.join("q/b.md")).unwrap(),
            Path::new("../_live/b.md")
        );
        assert_eq!(
            fs::read_link(root.join("_unscoped/d.md")).unwrap(),
            Path::new("../_live/d.md"),
            "a reserved project key is a project (ar-3294)"
        );
        assert!(!is_link(root.join("p/c.md")));
        assert!(!is_link(root.join("_archive/a.md")));
    }

    #[test]
    fn readlink_f_resolves_a_missing_last_part_and_a_dangling_link() {
        let s = Scratch::new("readlink");
        assert_eq!(readlink_f(&s.0.join("x")).unwrap(), s.0.join("x"));
        symlink(s.0.join("target"), s.0.join("l")).unwrap();
        assert_eq!(readlink_f(&s.0.join("l")).unwrap(), s.0.join("target"));
        assert_eq!(readlink_f(&s.0.join("no/such/x")), None);
    }
}
