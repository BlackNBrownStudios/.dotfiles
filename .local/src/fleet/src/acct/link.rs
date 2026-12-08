//! `link` and `plans-store`: every account shares the main `~/.claude` setup, opens on its prompt
//! (first-run done), and `~/.claude/plans` is a link to `_live` in the plans store.

use super::accounts::Ctx;
use crate::clock;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, OpenOptionsExt};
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

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// `-e`, following links, or a dangling link (`-e || -L`).
fn present(p: &Path) -> bool {
    p.exists() || is_link(p)
}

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
fn link_over(target: &Path, at: &Path) -> std::io::Result<()> {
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
        if present(dst) && !dst.is_dir() {
            fs::remove_file(dst)?;
        }
        return symlink(fs::read_link(src)?, dst);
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

/// `cp -p file to`.
fn copy_file_p(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::metadata(src)?;
    fs::copy(src, dst)?;
    fs::File::options().write(true).open(dst)?.set_times(
        fs::FileTimes::new()
            .set_modified(meta.modified()?)
            .set_accessed(meta.accessed()?),
    )
}

/// The plans store's dir, from the store registry's own reader (`store_dir plans`, agent-store.sh).
fn plans_root(c: &Ctx) -> Option<PathBuf> {
    let lib = c.local.join("lib/agent-store.sh");
    let out = std::process::Command::new("bash")
        .args(["-c", ". \"$1\" && store_dir plans", "_"])
        .arg(&lib)
        .stderr(std::process::Stdio::inherit())
        .output()
        .ok()?;
    let root = String::from_utf8(out.stdout).ok()?;
    let root = root.trim_end_matches('\n');
    (out.status.success() && !root.is_empty()).then(|| PathBuf::from(root))
}

/// `plans-store [--init]`: Claude Code writes plans to `~/.claude/plans`; the one store is `_live`
/// in the plans store, which store-sync versions and carries to peers, and `~/.claude/plans` is a
/// link to it. A project's entry in `<plans store>/<project>/` is a relative link `../_live/<name>`
/// (85-sync-plans.sh), so it resolves in every clone. A machine links only once `_live` exists,
/// which on a peer means git brought it; the first machine passes `--init`. Two machines each
/// creating `_live` would collide on every plan name in the merge. Exit 1 when it cannot.
pub fn plans_store(c: &Ctx, init: bool) -> i32 {
    let Some(root) = plans_root(c) else { return 1 };
    let live = root.join("_live");
    let main = c.main_dir.join("plans");
    if fs::read_link(&main).ok().as_deref() != Some(live.as_path()) {
        if !live.is_dir() {
            if !init {
                return 0;
            }
            let made = if main.is_dir() && !is_link(&main) {
                fs::create_dir_all(&root).and_then(|_| fs::rename(&main, &live))
            } else {
                fs::create_dir_all(&live)
            };
            if let Err(e) = made {
                eprintln!("claude-acct: {}: {e}", live.display());
                return 1;
            }
        }
        // Still here: a peer's own plans dir, or the old link to the store's top level
        // (setup_ai_memory made it), whose top-level plans were the store. Each joins _live: a name
        // _live lacks, or a newer copy.
        for e in merge_entries(&main) {
            let n = live.join(e.file_name().unwrap_or_default());
            if (!present(&n) || newer(&e, &n)) && copy_tree(&e, &n).is_err() {
                eprintln!(
                    "claude-acct: cannot copy {} into {}",
                    e.display(),
                    live.display()
                );
                return 1;
            }
        }
        if main.is_dir() && !is_link(&main) {
            let mut parked = PathBuf::from(format!(
                "{}.pre-live-{}",
                main.display(),
                clock::local_day(clock::now())
            ));
            if parked.exists() {
                parked = PathBuf::from(format!("{}.{}", parked.display(), std::process::id()));
            }
            if let Err(e) = fs::rename(&main, &parked) {
                eprintln!("claude-acct: {}: {e}", main.display());
                return 1;
            }
            eprintln!(
                "claude-acct: merged {} into {}, the old dir is {}",
                main.display(),
                live.display(),
                parked.display()
            );
        }
        if main.exists() && !is_link(&main) {
            eprintln!("claude-acct: {} is not a dir, left as is", main.display());
            return 1;
        }
        let linked = fs::create_dir_all(main.parent().unwrap_or(Path::new("/")))
            .and_then(|_| link_over(&live, &main));
        if let Err(e) = linked {
            eprintln!("claude-acct: {}: {e}", main.display());
            return 1;
        }
    }
    project_twins(&root, &live);
    0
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
            if newer(&f, &l) && copy_file_p(&f, &l).is_err() {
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
    let text = fs::read(&f).unwrap_or_default();
    if text.is_empty() {
        let _ = fs::write(&f, "{\"hasCompletedOnboarding\": true}\n");
        return;
    }
    let text = String::from_utf8(text).unwrap_or_default();
    let done = crate::json::parse(&text).is_some_and(|v| match v {
        crate::json::Value::Obj(kv) => kv
            .iter()
            .rev()
            .find(|(k, _)| k == "hasCompletedOnboarding")
            .is_some_and(|(_, v)| *v == crate::json::Value::Bool(true)),
        _ => false,
    });
    if done {
        return;
    }
    let Some(new) = crate::json::set_top_key(&text, "hasCompletedOnboarding", "true") else {
        eprintln!(
            "claude-acct: {name}: {} is not JSON, first-run left as is",
            f.display()
        );
        return;
    };
    let tmp = PathBuf::from(format!("{}.{}.tmp", f.display(), std::process::id()));
    let wrote = fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut t| t.write_all(new.as_bytes()))
        .and_then(|_| fs::rename(&tmp, &f));
    if wrote.is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// `link`: the plans store first (so the accounts below share the linked store), then per account
/// first-run done and a link to each SHARED entry of main.
pub fn link(c: &Ctx) {
    plans_store(c, false);
    let day = clock::local_day(clock::now());
    for (name, dir) in c.accounts() {
        first_run_done(c, &name, &dir);
        if dir.is_empty() || !Path::new(&dir).is_dir() {
            continue;
        }
        for e in SHARED {
            let from = c.main_dir.join(e);
            if !from.exists() {
                continue;
            }
            // One hop to the real file: Claude Code follows a single symlink and renames a temp
            // file over its target, so linking to a stow link would replace that link.
            let Some(src) = readlink_f(&from) else {
                continue;
            };
            let dst = Path::new(&dir).join(e);
            if is_link(&dst) && readlink_f(&dst).as_deref() == Some(src.as_path()) {
                // Already shares main's entry; repoint a two-hop link at the real file.
                if fs::read_link(&dst).ok().as_deref() != Some(src.as_path()) {
                    let _ = link_over(&src, &dst);
                }
                continue;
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
            if present(&dst) {
                // Never delete what an account already had: park it for a manual merge.
                let mut bk = Path::new(&dir).join(format!(".pre-share-{day}"));
                let _ = fs::create_dir_all(&bk);
                if bk.join(e).exists() {
                    bk = bk.join(std::process::id().to_string());
                    let _ = fs::create_dir_all(&bk);
                }
                if let Err(err) = fs::rename(&dst, bk.join(e)) {
                    eprintln!(
                        "claude-acct: {name}: cannot move {e} to {}/: {err}",
                        bk.display()
                    );
                    continue;
                }
                eprintln!(
                    "claude-acct: {name}: moved existing {e} to {}/",
                    bk.display()
                );
            }
            if let Err(err) = symlink(&src, &dst) {
                eprintln!("claude-acct: {name}: cannot link {}: {err}", dst.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn ctx(root: &Path) -> Ctx {
        Ctx {
            home: root.join("h"),
            main_dir: root.join("h/.claude"),
            accounts_file: root.join("accounts"),
            token_dir: root.join("tokens"),
            local: root.join(".local"),
            entry: root.join(".local/src/claude-acct/claude-acct"),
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
        assert!(is_link(&c.home.join(".claude.json")));
        let v = crate::json::parse(&fs::read_to_string(&real).unwrap()).unwrap();
        assert_eq!(
            v.get("hasCompletedOnboarding"),
            Some(&crate::json::Value::Bool(true))
        );
        assert_eq!(v.get("numStartups"), Some(&crate::json::Value::Num(1.0)));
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
        assert_eq!(
            fs::read_link(alt.join("settings.json")).unwrap(),
            s.0.join("real-settings.json"),
            "one hop to the real file"
        );
        assert_eq!(
            fs::read_link(alt.join("sessions")).unwrap(),
            c.main_dir.join("sessions")
        );
        assert_eq!(
            fs::read_to_string(c.main_dir.join("sessions/2.json")).unwrap(),
            "alt"
        );
        assert_eq!(
            fs::read_to_string(c.main_dir.join("sessions/1.json")).unwrap(),
            "main"
        );
        let bk = alt.join(format!(".pre-share-{}", clock::local_day(clock::now())));
        assert_eq!(fs::read_to_string(bk.join("CLAUDE.md")).unwrap(), "its own");
        assert_eq!(
            fs::read_to_string(bk.join("sessions/1.json")).unwrap(),
            "clash"
        );
        assert!(
            !alt.join("hooks").exists(),
            "main has none, so nothing links"
        );
        // a rerun changes nothing
        let stamp = fs::symlink_metadata(alt.join("CLAUDE.md"))
            .unwrap()
            .modified()
            .unwrap();
        link(&c);
        assert_eq!(
            fs::symlink_metadata(alt.join("CLAUDE.md"))
                .unwrap()
                .modified()
                .unwrap(),
            stamp
        );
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
        assert!(!is_link(&root.join("p/c.md")));
        assert!(!is_link(&root.join("_archive/a.md")));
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
