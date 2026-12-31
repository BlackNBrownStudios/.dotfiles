//! `git-store-fsck`: is every git store and main checkout intact after a crash?
//!
//! - `git-store-fsck boot`: after an unclean boot (`boot-cause last`) check every store, after a clean
//!   one only those the last check found damaged (`git-store-fsck.service`).
//! - `git-store-fsck [repo]...`: check the named repos now, or every store with none named.
//!
//! An unclean shutdown can leave a zero-byte loose object: on 2026-11-20 one in ~/.notes stopped every
//! notes sync for a day with nothing paging (ar-4466). The stores are the agent store root, ~/.notes and every
//! checkout in project-map.json's `paths`; one that is not on this machine is skipped. A repo fails on
//! a zero-byte object or pack file (a zero-byte blob passes --connectivity-only), or when `git fsck
//! --connectivity-only` exits non-zero. The commit-graph and reflogs are left out: both list commits gc
//! has pruned (~/.dotfiles had 45 on 2026-11-21) and neither is data.
//! Exit 0 intact or skipped, 1 a repo failed, 2 usage. A failure leaves the unit failed, which the
//! systemd-user-failed watch pages; `systemctl --user start git-store-fsck` after the repair re-checks
//! and clears it, and a clean reboot does not: it re-checks the damaged ones. A project-map that is
//! there but cannot be read fails too. Reading guide: docs/operations/boot-cause.md.

use crate::deploy::home;
use fleet_base::json;
use std::path::{Path, PathBuf};
use std::process::Command;

const TOOL: &str = "git-store-fsck";
/// One repo's fsck must not hold the boot unit forever: ucp, the largest, takes about 2 s, and the
/// unit's TimeoutStartSec (1 h) covers this for every store in the map (22 on 2026-11-21).
const FSCK_TIMEOUT: &str = "120"; // mechanism: a guard on a hung fsck

const HELP: &str = "git-store-fsck - is every git store and main checkout intact after a crash?

  git-store-fsck boot        after an unclean boot (boot-cause last) check every store, after a clean one
                             only those the last check found damaged (git-store-fsck.service)
  git-store-fsck [repo]...   check the named repos now, or every store with none named
";

/// The repos the last check found damaged, one a line. A clean boot re-checks them, so a store still
/// damaged after a clean reboot keeps the unit failed; a passing check takes a repo off.
fn damaged_file() -> PathBuf {
    let state = fleet_base::env_set("GIT_STORE_FSCK_STATE").unwrap_or_else(|| {
        let base = fleet_base::env_set("XDG_STATE_HOME")
            .unwrap_or_else(|| format!("{}/.local/state", home()));
        format!("{base}/{TOOL}")
    });
    Path::new(&state).join("damaged")
}

/// What `stores` found: the repos on this machine, and why the project map was not read, if so.
struct Stores {
    repos: Vec<String>,
    map_err: Option<String>,
}

/// The `paths` keys of the project map text, sorted; Err says why it cannot be read.
fn map_paths(text: &str) -> Result<Vec<String>, String> {
    let v = json::parse(text).ok_or("invalid JSON")?;
    match v.at("paths") {
        json::Value::Null => Ok(Vec::new()),
        p @ json::Value::Obj(_) => {
            let mut keys: Vec<String> = p.entries().iter().map(|(k, _)| k.clone()).collect();
            keys.sort();
            Ok(keys)
        }
        _ => Err("`paths` is not an object".to_string()),
    }
}

/// Every store on this machine. A map that is there but cannot be read fails the check, never a quiet
/// pass over the two stores alone.
fn stores() -> Stores {
    let map = crate::map_path();
    let mut list = vec![
        agent_core::store::root().to_string_lossy().into_owned(),
        fleet_base::env_set("NOTES_DIR").unwrap_or_else(|| format!("{}/.notes", home())),
    ];
    let mut map_err = None;
    if map.is_file() {
        match std::fs::read_to_string(&map)
            .map_err(|e| e.to_string())
            .and_then(|t| map_paths(&t))
        {
            Ok(keys) => list.extend(keys),
            Err(e) => {
                map_err = Some(format!(
                    "{TOOL}: {} could not be read ({e}), so no project checkout was checked",
                    map.display()
                ))
            }
        }
    }
    let mut repos: Vec<String> = Vec::new();
    for r in list {
        let r = r.trim_end_matches('/').to_string();
        // A zero-byte HEAD makes git call the repo "not a git repository", so presence is .git, not git.
        if !r.trim().is_empty() && !repos.contains(&r) && Path::new(&r).join(".git").exists() {
            repos.push(r);
        }
    }
    Stores { repos, map_err }
}

/// Keep the damaged list current: `repo` off it when `ok`, on it otherwise.
fn remember(repo: &str, ok: bool) {
    let file = damaged_file();
    let Some(text) = fleet_store::store::read_or_set_aside(&file) else {
        return;
    };
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| *l != repo)
        .map(String::from)
        .collect();
    if !ok {
        lines.push(repo.to_string());
    }
    if let Some(dir) = file.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    if lines.is_empty() {
        let _ = std::fs::remove_file(&file);
        return;
    }
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    agent_core::files::report_write(&file, agent_core::files::replace(&file, body));
}

/// The empty object files under `objects`: a loose object (`objects/xx/...`) or a pack or its index.
/// `.promisor` and `.keep` files are empty by design (a partial clone holds hundreds); objects are not.
fn empty_objects(objects: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, hex: bool, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                let fan = depth == 0
                    && name.len() == 2
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
                walk(&p, depth + 1, hex || fan, out);
            } else if meta.is_file()
                && meta.len() == 0
                && (hex || name.ends_with(".pack") || name.ends_with(".idx"))
            {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(objects, 0, false, &mut out);
    out.sort();
    out.truncate(3);
    out
}

/// None when `repo` is intact, else the line saying why.
fn check(repo: &str) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.args([
        "-C",
        repo,
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
    ]);
    let out = match fleet_base::output(&mut cmd) {
        Ok(o) if o.status.success() => o,
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).into_owned();
            return Some(format!(
                "{repo}: git cannot open it: {}",
                crate::sms::read::last_line(&err)
            ));
        }
        Err(e) => return Some(format!("{repo}: git cannot open it: {e}")),
    };
    let gd = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let empty = empty_objects(&Path::new(&gd).join("objects"));
    if !empty.is_empty() {
        let names: String = empty.iter().map(|p| format!("{} ", p.display())).collect();
        return Some(format!("{repo}: zero-byte object file: {names}"));
    }
    let mut cmd = Command::new("timeout");
    cmd.args([
        FSCK_TIMEOUT,
        "git",
        "-C",
        repo,
        "-c",
        "core.commitGraph=false",
        "fsck",
        "--connectivity-only",
        "--no-dangling",
        "--no-reflogs",
        "--no-progress",
    ]);
    let out = match fleet_base::output(&mut cmd) {
        Ok(out) => out,
        Err(e) => return Some(format!("{repo}: git fsck could not run: {e}")),
    };
    if out.status.success() {
        return None;
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let first: String = err.lines().next().unwrap_or("").chars().take(200).collect();
    Some(format!(
        "{repo}: git fsck --connectivity-only exit {}: {first}",
        fleet_base::rc_of(out.status)
    ))
}

/// Every repo checked, the bad ones named; 1 when any failed.
fn check_all(repos: &[String], map_err: Option<String>) -> i32 {
    let (mut bad, mut n) = (0, 0);
    for r in repos {
        // A store removed since it was found damaged has nothing left to repair.
        if !Path::new(r).exists() {
            println!("{TOOL}: {r} is not on this machine, skipped");
            remember(r, true);
            continue;
        }
        n += 1;
        match check(r) {
            None => remember(r, true),
            Some(why) => {
                println!("{why}");
                bad += 1;
                remember(r, false);
            }
        }
    }
    if let Some(e) = map_err {
        println!("{e}");
        bad += 1;
    }
    if bad > 0 {
        println!("{TOOL}: {bad} of {n} git stores damaged; repair each (refetch the object from origin, never rewrite history), then systemctl --user start git-store-fsck");
        return 1;
    }
    println!("{TOOL}: {n} git stores intact");
    0
}

/// Whether the record `boot-cause last --json` printed is this boot's and says the previous shutdown
/// was clean. A record for another boot, or none, is a boot nobody classified, so it is unclean.
fn previous_clean(record: &str, boot_id: &str) -> bool {
    json::parse(record).is_some_and(|r| {
        r.str_at("boot_id") == boot_id && r.at("previous").str_at("shutdown") == "clean"
    })
}

fn boot() -> i32 {
    // boot-cause-record.service ran first (After=).
    let record = fleet_base::checkout::local()
        .ok()
        .and_then(|l| {
            let mut cmd = Command::new(l.join("bin/boot-cause"));
            cmd.args(["last", "--json"]);
            fleet_base::output(&mut cmd).ok()
        })
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let me = fleet_base::env_set("BOOT_CAUSE_BOOT_ID").unwrap_or_else(|| {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .unwrap_or_default()
            .trim_end()
            .to_string()
    });
    if !record.trim().is_empty() && previous_clean(&record, &me) {
        let damaged: Vec<String> = std::fs::read_to_string(damaged_file())
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();
        if damaged.is_empty() {
            println!("{TOOL}: the previous boot shut down cleanly; nothing to check");
            return 0;
        }
        println!("{TOOL}: the previous boot shut down cleanly; re-checking the stores the last check found damaged");
        return check_all(&damaged, None);
    }
    let s = stores();
    check_all(&s.repos, s.map_err)
}

pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("boot") => boot(),
        Some("-h" | "--help") => {
            print!("{HELP}");
            0
        }
        Some(f) if f.starts_with('-') => {
            eprintln!("{TOOL}: unknown flag {f}");
            2
        }
        None => {
            let s = stores();
            check_all(&s.repos, s.map_err)
        }
        Some(_) => check_all(args, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_paths_are_the_sorted_keys_and_a_bad_map_says_why() {
        assert_eq!(
            map_paths(r#"{"paths":{"/b":"b","/a":"a"}}"#).unwrap(),
            ["/a", "/b"]
        );
        assert!(map_paths("{}").unwrap().is_empty());
        assert!(map_paths("{").is_err());
        assert!(map_paths(r#"{"paths":[1]}"#).is_err());
    }

    #[test]
    fn only_this_boots_clean_record_skips_the_check() {
        let rec =
            |id: &str, s: &str| format!(r#"{{"boot_id":"{id}","previous":{{"shutdown":"{s}"}}}}"#);
        assert!(previous_clean(&rec("b1", "clean"), "b1"));
        assert!(!previous_clean(&rec("b0", "clean"), "b1"));
        assert!(!previous_clean(&rec("b1", "crash"), "b1"));
        assert!(!previous_clean("not json", "b1"));
    }

    #[test]
    fn a_zero_byte_loose_object_or_pack_counts_and_a_promisor_does_not() {
        let t = std::env::temp_dir().join(format!("fsck-{}", std::process::id()));
        let o = t.join("objects");
        std::fs::create_dir_all(o.join("ab")).unwrap();
        std::fs::create_dir_all(o.join("pack")).unwrap();
        std::fs::write(o.join("ab/cdef"), "").unwrap();
        std::fs::write(o.join("ab/full"), "x").unwrap();
        std::fs::write(o.join("pack/p.pack"), "").unwrap();
        std::fs::write(o.join("pack/p.promisor"), "").unwrap();
        let found = empty_objects(&o);
        let _ = std::fs::remove_dir_all(&t);
        assert_eq!(found, [o.join("ab/cdef"), o.join("pack/p.pack")]);
    }
}
