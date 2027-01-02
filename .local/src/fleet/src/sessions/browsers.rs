//! The agent's Playwright browsers: which are open, how long each has sat idle, and which a tick
//! closes. A Playwright MCP session opens a headed browser on a profile under
//! `~/.cache/ms-playwright/mcp-*`, and it stays open after the session ends (a window per
//! finished session, 2026-11-30, ar-6856).
//!
//! The tick closes, in order: every browser idle for `idle_min`, then the least recently used ones
//! beyond `cap` that have been idle `grace_min` too. Idle is the newest write to the profile's
//! history, cookies and session store, so a page the agent is still driving keeps its window. A
//! task of over an hour on one page, with no navigation, reads as idle: the price of a signal that
//! needs no compositor. Closing is SIGTERM to the browser's main process, which is what closing its
//! window does: the MCP opens a new one on its next call. Only processes of this user whose profile
//! is under the Playwright root match, so the human's own browser never does.

use agent_core::procmap::euid;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The files whose newest write is a browser's last activity, in the order the bash read them.
const ACTIVITY: [&str; 8] = [
    "places.sqlite",
    "places.sqlite-wal",
    "cookies.sqlite-wal",
    "sessionstore-backups/recovery.jsonlz4",
    "History",
    "Cookies",
    "Default/History",
    "Default/Cookies",
];

/// One agent browser's main process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    /// Last activity, epoch seconds.
    pub act: i64,
    pub pid: String,
    pub profile: String,
}

/// The thresholds a pass applies, in minutes and windows.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    pub idle_min: i64,
    pub cap: i64,
    pub grace_min: i64,
}

/// A browser a pass closes and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub pid: String,
    pub profile: String,
    pub why: String,
}

/// The profile a browser's command line names: `--user-data-dir=<dir>`, or the word after
/// `-profile`, `--profile` or `--user-data-dir`. None for a content process (`--type=...`,
/// `-contentproc`), which is no browser of its own, and for a command line with no profile.
pub fn profile_of(cmdline: &[u8]) -> Option<String> {
    let mut profile: Option<String> = None;
    let mut prev: &[u8] = b"";
    // Only a NUL-ended argument counts, as the bash `read -d ''` loop took them.
    let mut args: Vec<&[u8]> = cmdline.split(|b| *b == 0).collect();
    args.pop();
    for arg in args {
        if arg.starts_with(b"--type=") || arg == b"-contentproc" {
            return None;
        }
        if let Some(dir) = arg.strip_prefix(b"--user-data-dir=") {
            profile = Some(String::from_utf8_lossy(dir).into_owned());
        } else if matches!(prev, b"-profile" | b"--profile" | b"--user-data-dir") {
            profile = Some(String::from_utf8_lossy(arg).into_owned());
        }
        prev = arg;
    }
    profile
}

pub(crate) fn mtime(p: &Path) -> Option<i64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    })
}

/// Each agent browser under `proc`: a process of `uid` whose profile is under `root/mcp-*`, with
/// its last activity (the newest profile write, else the process's own start).
pub fn list(proc: &Path, root: &str, uid: u32) -> Vec<Browser> {
    let prefix = format!("{root}/mcp-");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(proc)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        })
        .collect();
    dirs.sort();
    let mut out = Vec::new();
    for d in dirs {
        if std::fs::metadata(&d).map_or(true, |m| m.uid() != uid) {
            continue;
        }
        let Some(profile) = std::fs::read(d.join("cmdline"))
            .ok()
            .and_then(|c| profile_of(&c))
            .filter(|p| p.starts_with(&prefix))
        else {
            continue;
        };
        let newest = ACTIVITY
            .iter()
            .filter_map(|f| mtime(&Path::new(&profile).join(f)))
            .max()
            .filter(|t| *t > 0);
        // No profile write yet: a browser just opened counts from its start.
        let Some(act) = newest.or_else(|| mtime(&d)) else {
            continue;
        };
        let pid = d
            .file_name()
            .expect("the filter above kept named dirs")
            .to_string_lossy()
            .into_owned();
        out.push(Browser { act, pid, profile });
    }
    out
}

/// The browsers a pass at `now` closes, most recently used first, one a profile (a wrapper or
/// helper on the same profile is not a second window).
pub fn plan(mut found: Vec<Browser>, now: i64, rule: Rule) -> Vec<Close> {
    // `sort -rn` of "act pid profile" lines: newest first, ties by the rest of the line, reversed.
    found.sort_by(|a, b| {
        (b.act, format!("{} {}", b.pid, b.profile))
            .cmp(&(a.act, format!("{} {}", a.pid, a.profile)))
    });
    let mut seen = std::collections::HashSet::new();
    let (idle_s, grace_s) = (rule.idle_min * 60, rule.grace_min * 60);
    let mut keep = 0;
    let mut out = Vec::new();
    for b in found {
        if !seen.insert(b.profile.clone()) {
            continue;
        }
        let age = now - b.act;
        let why = if age >= idle_s {
            format!("idle {}m", age / 60)
        } else if keep >= rule.cap && age >= grace_s {
            format!("over the cap of {}", rule.cap)
        } else {
            keep += 1;
            continue;
        };
        out.push(Close {
            pid: b.pid,
            profile: b.profile,
            why,
        });
    }
    out
}

/// One pass: names each browser it closes on stderr, then sends it SIGTERM. The line comes first,
/// so the log is the proof and nothing waits on a process.
pub fn reap(proc: &Path, root: &str, rule: Rule, now: i64) {
    for c in plan(list(proc, root, euid()), now, rule) {
        let name = c.profile.rsplit('/').next().unwrap_or_default();
        eprintln!(
            "fleet-sessions: closed agent browser pid {} ({name}): {}",
            c.pid, c.why
        );
        let _ = fleet_base::status(
            std::process::Command::new("kill")
                .args(["-TERM", &c.pid])
                .stderr(std::process::Stdio::null()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const RULE: Rule = Rule {
        idle_min: 60,
        cap: 4,
        grace_min: 10,
    };

    fn b(act: i64, pid: &str, profile: &str) -> Browser {
        Browser {
            act,
            pid: pid.into(),
            profile: profile.into(),
        }
    }

    #[test]
    fn a_profile_is_named_by_either_flag_form_and_a_content_process_has_none() {
        assert_eq!(
            profile_of(b"firefox\0-profile\0/r/mcp-a\0"),
            Some("/r/mcp-a".into())
        );
        assert_eq!(
            profile_of(b"chrome\0--user-data-dir=/r/mcp-b\0--x\0"),
            Some("/r/mcp-b".into())
        );
        assert_eq!(
            profile_of(b"chrome\0--user-data-dir\0/r/mcp-c\0"),
            Some("/r/mcp-c".into())
        );
        assert_eq!(
            profile_of(b"firefox\0-contentproc\0-profile\0/r/mcp-a\0"),
            None
        );
        assert_eq!(
            profile_of(b"chrome\0--type=renderer\0--user-data-dir=/r/mcp-a\0"),
            None
        );
        assert_eq!(profile_of(b"bash\0-c\0true\0"), None);
        // an argument the NUL did not end is not one
        assert_eq!(profile_of(b"firefox\0-profile\0/r/mcp-a"), None);
    }

    #[test]
    fn the_list_is_this_users_browsers_under_the_root_and_nothing_else() {
        let s = Scratch::new("browsers-list");
        let root = s.0.join("ms-playwright");
        let proc = s.0.join("proc");
        let mine = |pid: &str, args: &str| write(&proc.join(pid).join("cmdline"), args);
        mine(
            "11",
            &format!("firefox\0-profile\0{}/mcp-firefox-a\0", root.display()),
        );
        mine(
            "12",
            &format!("firefox\0-profile\0{}/human\0", s.0.display()),
        );
        mine(
            "13",
            &format!(
                "firefox\0-contentproc\0-profile\0{}/mcp-firefox-a\0",
                root.display()
            ),
        );
        write(&proc.join("self/cmdline"), "x\0");
        let wal = root.join("mcp-firefox-a/places.sqlite-wal");
        write(&wal, "");
        let got = list(&proc, root.to_str().unwrap(), euid());
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].pid, "11");
        assert_eq!(got[0].act, mtime(&wal).unwrap());
        // NEGATIVE CONTROL: another user's process is never listed
        assert!(list(&proc, root.to_str().unwrap(), euid().wrapping_add(1)).is_empty());
    }

    #[test]
    fn a_browser_with_no_profile_write_counts_from_its_start() {
        let s = Scratch::new("browsers-start");
        let root = s.0.join("ms-playwright");
        let proc = s.0.join("proc");
        write(
            &proc.join("21/cmdline"),
            &format!("firefox\0-profile\0{}/mcp-new\0", root.display()),
        );
        let got = list(&proc, root.to_str().unwrap(), euid());
        assert_eq!(got[0].act, mtime(&proc.join("21")).unwrap());
    }

    #[test]
    fn idle_ones_close_and_the_cap_spares_a_browser_used_within_its_grace() {
        let now = 100_000;
        let ago = |m: i64| now - m * 60;
        let mut found = vec![
            b(ago(61), "1", "/r/mcp-idle"),
            b(ago(59), "2", "/r/mcp-edge"),
        ];
        for (i, m) in [1, 2, 3, 4, 5, 11, 12].iter().enumerate() {
            found.push(b(ago(*m), &format!("{}", 10 + i), &format!("/r/mcp-m{m}")));
        }
        let closed: Vec<(String, String)> = plan(found, now, RULE)
            .into_iter()
            .map(|c| (c.profile, c.why))
            .collect();
        let want = [
            ("/r/mcp-m11", "over the cap of 4"),
            ("/r/mcp-m12", "over the cap of 4"),
            ("/r/mcp-edge", "over the cap of 4"),
            ("/r/mcp-idle", "idle 61m"),
        ];
        // five used within 5m all stay, though that is one over the cap
        assert_eq!(
            closed,
            want.map(|(p, w)| (p.to_string(), w.to_string())).to_vec()
        );
    }

    #[test]
    fn two_processes_on_one_profile_are_one_window() {
        let now = 100_000;
        let found = vec![
            b(now - 61 * 60, "1", "/r/mcp-a"),
            b(now - 70 * 60, "2", "/r/mcp-a"),
        ];
        let closed = plan(found, now, RULE);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].pid, "1", "the most recently used of the profile");
    }

    #[test]
    fn a_browsers_last_use_is_its_newest_profile_write_not_its_start() {
        let s = Scratch::new("browsers-written");
        let (root, proc) = (s.0.join("ms-playwright"), s.0.join("proc"));
        write(
            &proc.join("31/cmdline"),
            &format!("firefox\0-profile\0{}/mcp-used\0", root.display()),
        );
        let at = |file: &str, secs: u64| {
            let f = root.join("mcp-used").join(file);
            write(&f, "");
            let f = std::fs::File::options().write(true).open(&f).unwrap();
            f.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        at("places.sqlite", 1_700_000_000);
        at("places.sqlite-wal", 1_700_000_600);
        let got = list(&proc, root.to_str().unwrap(), euid());
        assert_eq!(got[0].act, 1_700_000_600);
    }
}
