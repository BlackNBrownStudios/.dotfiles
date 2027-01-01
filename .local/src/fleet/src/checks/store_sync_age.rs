//! store-sync-age - is the ~/.agent store sync current, and with --notes the ~/.notes one?
//!
//!   store-sync-age [--max-min N] [--origin] [--peers] [--notes] [--if-peer] [sync.log]
//!
//! store-sync logs a COMPLETE line each time origin (Forgejo) took HEAD, pushed or already up to
//! date; BACKUP, SKIP and ERROR lines mean it did not reach Forgejo. Exit 0 when the newest COMPLETE
//! line is at most N minutes old (default 30), 1 when it is older. A missing log or no COMPLETE
//! line prints `unreadable: ...`, which the Sentinel companion reads as "could not check". A merge
//! conflict with origin (the `conflict` file beside the log) is stuck, exit 1, whatever the COMPLETE
//! line says, and so is a losing side store-sync kept in lost/ beside it. --peers also asks each
//! worker that joined the store about its own, so the watch sees a stuck worker; one
//! that does not answer is fleet-liveness's. Every red line under --peers names its host,
//! `store sync red on <host>: ...`, this one's too: the probe runs on the fleet-lease holder,
//! which may be a worker (ar-10911). --notes also judges this machine's notes store
//! (store-sync --store notes keeps its log outside the vault) the same way: on 2026-11-20 a
//! zero-byte object stopped every notes sync for a day while this read ~/.agent only. With --peers it
//! asks each worker for its notes store too: razer-laptop's notes sat in a merge conflict from
//! 2026-11-25 with no red, since only this machine's notes were read (ar-7897).
//! --if-peer judges only the stores a machine has: it skips the agent store, saying nothing, on a
//! machine that never joined it (no `peer` beside the log), and the notes store on one with no notes
//! sync.log (or conflict file) yet. It applies to each store on its own. That is what --peers asks
//! each worker, whose stores only it can resolve.
//! --origin asks only whether this store reaches origin, so a lost side (the sync goes on) is not
//! red: fleet-dispatch reads it before placing on a worker and before counting a worker miss
//! (ar-7271).
//! --peers also counts the agent store's commits over the last day, every host's, in the clone the log
//! belongs to: over DAY_COMMITS, and still running at that rate in the last hour, is red. They grew from a
//! coordination sync per write to 18,779 a day on 2026-12-31 with no red (ar-13273). In the same clone it
//! names each file whose whole versions are what fills the store (`store_churn`).
//!
//! A worker runs this by name over ssh (`fleet-host-run <worker> store-sync-age ...`), so its flags,
//! lines and exit codes are an interface every machine's copy shares.

use super::store_churn;
use crate::deploy::classify::strip_last;
use agent_core::forge::remote::git_cmd;
use fleet_store::hosts;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ME: &str = "store-sync-age";
/// mechanism: the bash default limit, in minutes, the store-sync-fresh watch reads.
const MAX_MIN: &str = "30";
/// mechanism: `cut -c1-200` on the last problem line, so one long error does not flood the verdict.
const WHY_BYTES: usize = 200;
/// mechanism: the bash tool's usage exit, which callers and the bats tests read (not EX_USAGE's 64).
const USAGE: i32 = 2;

/// The day's store commits above which the syncs' pace is broken: about 5,500 when 2026-12-31 is replayed at one
/// background sync a minute per host, 8,300 with both hosts never idle.
/// mechanism: a fault line, not an operator choice; measured: 18,779 in 24 h on 2026-12-31 with them unpaced.
const DAY_COMMITS: i64 = 10_000;

struct Opts {
    max_min: String,
    origin: bool,
    peers: bool,
    notes: bool,
    if_peer: bool,
    log: String,
    notes_log: String,
}

/// The flags and log path from the command line; Err is the exit code.
fn parse_opts(args: &[String], home: &str) -> Result<Opts, i32> {
    let root = agent_core::store::root().display().to_string();
    let mut o = Opts {
        max_min: MAX_MIN.to_string(),
        origin: false,
        peers: false,
        notes: false,
        if_peer: false,
        log: fleet_base::var_or("AGENT_SYNC_LOG", &format!("{root}/.sync/sync.log")),
        notes_log: fleet_base::var_or(
            "NOTES_SYNC_LOG",
            &format!("{home}/.local/state/notes-sync/sync.log"),
        ),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--max-min" => match it.next() {
                Some(v) => o.max_min = v.clone(),
                None => return Err(usage("--max-min needs a number")),
            },
            "--origin" => o.origin = true,
            "--peers" => o.peers = true,
            "--notes" => o.notes = true,
            "--if-peer" => o.if_peer = true,
            f if f.starts_with('-') => return Err(usage(&format!("unknown flag {f}"))),
            _ => o.log = a.clone(),
        }
    }
    if o.max_min.is_empty() || !o.max_min.bytes().all(|b| b.is_ascii_digit()) {
        return Err(usage("--max-min wants whole minutes"));
    }
    Ok(o)
}

/// The clock, which a test fixes.
fn now() -> i64 {
    fleet_base::env_set("STORE_SYNC_NOW")
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or_else(fleet_base::clock::now)
}

/// The clone whose `.sync` holds `log`; a log outside one has no commits to judge.
fn clone_of(log: &str) -> Option<PathBuf> {
    let sync = PathBuf::from(dirname(log));
    let store = sync.parent()?;
    (sync.file_name()? == ".sync" && store.join(".git").exists()).then(|| store.to_path_buf())
}

/// Leads the lines with a red for each fault in the commits of the clone `log` belongs to, too many of them or a big
/// file stored whole by many; whether there was one. What git could not read is said, not red: the age verdict is
/// this probe's job.
fn add_commit_faults(log: &str, out: &mut Vec<String>) -> bool {
    let Some(store) = clone_of(log) else {
        return false;
    };
    let mut reds = Vec::new();
    for found in [commit_rate(&store), store_churn::red_line(&store, now())] {
        match found {
            Ok(red) => reds.extend(red.map(|l| own_host(l, false))),
            Err(why) => out.push(why),
        }
    }
    if reds.is_empty() {
        return false;
    }
    // The companion reads any `unreadable:` line as could-not-check, which would hide this red.
    for l in out.iter_mut().filter(|l| l.starts_with("unreadable:")) {
        *l = format!("agent store: {l}");
    }
    out.splice(0..0, reds);
    true
}

/// The red line on too many commits in `store`; Err is the line for a git that could not count them.
fn commit_rate(store: &Path) -> Result<Option<String>, String> {
    let since = |secs: i64| {
        let after = format!("--since=@{}", now() - secs);
        let mut c = git_cmd(store, &["rev-list", "--count", &after, "HEAD"]);
        c.stdin(Stdio::null()).stderr(Stdio::null());
        let (code, n) = fleet_base::code_and_out(&mut c);
        let n = n.trim().parse::<i64>().ok().filter(|_| code == 0);
        n.ok_or_else(|| "store sync commits: git could not count them".to_string())
    };
    let day = since(86_400)?;
    // The hour is counted only when the day asks for it.
    if day <= DAY_COMMITS {
        return Ok(None);
    }
    let hour = since(3_600)?;
    Ok(too_many(day, hour).then(|| format!("store sync commits: {day} in 24 h (limit {DAY_COMMITS}) and {hour} in the last hour; what makes them: agent-queue docs/troubleshooting.md")))
}

/// Over the day's limit, and the last hour still at that rate: a day already fixed clears within the hour.
fn too_many(day: i64, hour: i64) -> bool {
    day > DAY_COMMITS && hour > DAY_COMMITS / 24
}

/// Appends the notes store's line after the agent store's lines; returns the combined exit code.
fn add_notes_line(o: &Opts, home: &str, out: &mut Vec<String>, rc: i32) -> i32 {
    // A real red on one side must not hide behind the other side's unreadable line (the
    // companion reads any `unreadable:` line as could-not-check), so that line is labelled with
    // its store.
    let (nline, nok) = local_age(o, &o.notes_log, "notes ", home);
    let mut nline = if o.peers { own_host(nline, nok) } else { nline };
    if !nok && !nline.starts_with("unreadable:") {
        *out = std::mem::take(out)
            .into_iter()
            .map(|l| match l.strip_prefix("unreadable: ") {
                Some(rest) => format!("agent store: unreadable: {rest}"),
                None => l,
            })
            .collect();
    }
    if rc != 0
        && !out.iter().any(|l| l.starts_with("unreadable: "))
        && nline.starts_with("unreadable:")
    {
        nline = format!("notes store: {nline}");
    }
    out.push(nline);
    crate::core_cli::print_lines(std::mem::take(out));
    if rc != 0 {
        rc
    } else {
        i32::from(!nok)
    }
}

pub fn cli(args: &[String]) -> i32 {
    let home = fleet_base::var("HOME");
    let o = match parse_opts(args, &home) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    let (mut agent_skip, mut notes_skip) = (false, false);
    if o.if_peer {
        agent_skip = !Path::new(&format!("{}/peer", dirname(&o.log))).is_file();
        notes_skip = !(o.notes
            && (Path::new(&o.notes_log).is_file()
                || Path::new(&format!("{}/conflict", dirname(&o.notes_log))).exists()));
        if agent_skip && notes_skip {
            return 0;
        }
    }

    let (mut out, rc) = if agent_skip {
        (Vec::new(), 0)
    } else {
        let (mut out, rc) = agent_verdict(&o, &home);
        let red = o.peers && add_commit_faults(&o.log, &mut out);
        (out, if red { 1 } else { rc })
    };
    if !(o.notes && !notes_skip) {
        crate::core_cli::print_lines(out);
        return rc;
    }
    add_notes_line(&o, &home, &mut out, rc)
}

fn usage(why: &str) -> i32 {
    fleet_base::die(ME, USAGE, why)
}

/// `dirname`, as coreutils reads a path: `.` for a bare name, `/` for the root.
fn dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return if p.is_empty() { ".".into() } else { "/".into() };
    }
    match t.rfind('/') {
        None => ".".into(),
        Some(i) => match t[..i].trim_end_matches('/') {
            "" => "/".into(),
            d => d.into(),
        },
    }
}

/// A COMPLETE line as `grep -E '^\[[0-9-]+ [0-9:]+\] \[[^]]*\] COMPLETE:'` matches it.
fn is_complete(l: &str) -> bool {
    fn run(s: &str, ok: fn(u8) -> bool) -> usize {
        s.bytes().take_while(|b| ok(*b)).count()
    }
    let Some(s) = l.strip_prefix('[') else {
        return false;
    };
    let n = run(s, |b| b.is_ascii_digit() || b == b'-');
    let Some(s) = s
        .get(n..)
        .filter(|_| n > 0)
        .and_then(|s| s.strip_prefix(' '))
    else {
        return false;
    };
    let n = run(s, |b| b.is_ascii_digit() || b == b':');
    let Some(s) = s
        .get(n..)
        .filter(|_| n > 0)
        .and_then(|s| s.strip_prefix("] ["))
    else {
        return false;
    };
    s.find(']')
        .is_some_and(|i| s[i..].starts_with("] COMPLETE:"))
}

/// A line naming why a sync did not finish: `grep -E '\] (SKIP|ERROR|BACKUP|WARN):'`.
fn is_problem(l: &str) -> bool {
    ["SKIP", "ERROR", "BACKUP", "WARN"]
        .iter()
        .any(|w| l.contains(&format!("] {w}:")))
}

/// The newest COMPLETE line's stamp, and the newest problem line cut short, of a log's text.
/// tr: an unclean shutdown can leave a run of NUL bytes in the log (razer-laptop, 2026-11-28), and
/// grep then called it binary and printed no line after it, so a current sync read as stale.
fn newest(text: &str) -> (Option<&str>, Option<&str>) {
    let lines = || text.split('\n');
    let complete = lines().rfind(|l| is_complete(l));
    let stamp = complete.map(|l| {
        let s = &l[1..];
        s.find(']').map_or(s, |i| &s[..i])
    });
    let why = lines()
        .rfind(|l| is_problem(l))
        .map(|l| fleet_base::text::cut_bytes(l, WHY_BYTES));
    (stamp, why)
}

/// The verdict, from a COMPLETE stamp's age in minutes against the limit.
fn age_line(
    what: &str,
    stamp: &str,
    age_min: i64,
    max_min: &str,
    why: Option<&str>,
) -> (String, bool) {
    // `[ age -le max ]` errors, and so reads stale, on a limit past a shell integer.
    if max_min.parse::<i64>().is_ok_and(|m| age_min <= m) {
        return (
            format!("{what}store sync current: last COMPLETE {age_min} min ago (limit {max_min})"),
            true,
        );
    }
    let why = why.map_or(String::new(), |w| format!("; last problem: {w}"));
    (
        format!("{what}store sync stale: last COMPLETE {age_min} min ago at {stamp} (limit {max_min}){why}"),
        false,
    )
}

/// This machine's verdict line on `log`, and whether it is current (else stuck, stale or
/// unreadable). `what` ("notes ") leads a verdict so two stores' lines tell apart; an unreadable
/// line names its log already.
fn local_age(o: &Opts, log: &str, what: &str, home: &str) -> (String, bool) {
    let cf = format!("{}/conflict", dirname(log));
    if Path::new(&cf).exists() {
        let since = std::fs::metadata(&cf)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(String::new(), |d| {
                fleet_base::clock::local_minute(d.as_secs() as i64).replacen('T', " ", 1)
            });
        return (
            format!("{what}store sync stuck: a merge conflict with origin has stopped every sync since {since}; resolve it by hand (agent-queue docs/troubleshooting.md)"),
            false,
        );
    }
    // A merge-item last resort kept this side's copy of an item and the other side's as a file
    // here (store-sync's keep-ours, fleet store_sync::keep_ours): the sync goes on, but a write one host made is lost until settled.
    if !o.origin {
        let lost = lost_files(strip_last(log));
        if let Some(first) = lost.first().filter(|f| Path::new(f).exists()) {
            return (
                format!(
                    "{what}store sync lost a side: {} item copy(s) the merge could not keep, first {}; diff each against the live item, re-apply what it should keep (agent-queue set), then delete the file (agent-queue docs/troubleshooting.md)",
                    lost.len(),
                    agent_core::paths::tilde_in(Path::new(home), Path::new(first))
                ),
                false,
            );
        }
    }
    let Ok(bytes) = std::fs::read(log) else {
        return (format!("unreadable: {log} is missing"), false);
    };
    let bytes: Vec<u8> = bytes.into_iter().filter(|b| *b != 0).collect();
    let text = String::from_utf8_lossy(&bytes);
    let (stamp, why) = newest(&text);
    let Some(stamp) = stamp else {
        return (format!("unreadable: no COMPLETE line in {log}"), false);
    };
    let Some(then) = fleet_base::clock::epoch_of(stamp) else {
        return (
            format!("unreadable: cannot parse '{stamp}' in {log}"),
            false,
        );
    };
    let now = now();
    let age_min = (now - then) / 60;
    if age_min < 0 {
        return (
            format!("unreadable: newest COMPLETE stamp '{stamp}' is in the future in {log}"),
            false,
        );
    }
    age_line(what, stamp, age_min, &o.max_min, why)
}

/// The glob `<dir>/lost/*` as bash expands it: the names not starting with a dot, sorted.
fn lost_files(dir: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(format!("{dir}/lost"))
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
        .into_iter()
        .map(|n| format!("{dir}/lost/{n}"))
        .collect()
}

/// Asks each joined worker for its verdict: (red lines, names that did not answer).
/// How a red line names the host it is about, here and for each worker (`ask_peers`).
const RED_ON: &str = "store sync red on ";

/// With --peers, a red line about this host names it as a worker's does: the probe runs on the
/// fleet-lease holder, which may be a worker, so a bare line read as the workstation's. On 2026-12-31
/// razer-laptop held the lease and its own conflicts came out unnamed (ar-10911). A could-not-check
/// line stays bare, since the companion reads `unreadable:` only at a line's start.
fn own_host(line: String, ok: bool) -> String {
    if ok || line.starts_with("unreadable:") {
        line
    } else {
        format!("{RED_ON}{}: {line}", hosts::this_host())
    }
}

fn ask_peers(o: &Opts, roster: &str) -> (Vec<String>, Vec<String>) {
    let peers = hosts::but(&fleet_base::json::values(roster), &hosts::this_host());
    let host_run = hosts::host_run();
    let (mut red, mut quiet) = (Vec::new(), Vec::new());
    for name in peers {
        // A worker that never joined the store (no .sync/peer) has no sync to judge; one that joined
        // and cannot be read is as stuck as a stale one. Its last line, stderr too, says why.
        // --notes rides along: the worker's notes store is judged beside its agent store (ar-7897).
        let mut argv = vec![
            host_run.as_str(),
            name.as_str(),
            ME,
            "--if-peer",
            "--max-min",
            o.max_min.as_str(),
        ];
        if o.notes {
            argv.push("--notes");
        }
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r#"exec "$@" 2>&1"#, "sh"])
            .args(&argv)
            .env("FLEET_HOSTS_JSON", roster)
            .stdin(Stdio::null());
        let (code, out) = fleet_base::code_and_out(&mut cmd);
        match code {
            0 => {}
            hosts::SSH_LOST => quiet.push(name),
            _ => red.push(format!("{name}: {}", red_text(&out))),
        }
    }
    (red, quiet)
}

/// The agent store's lines, here and with --peers on every joined worker; its exit code.
fn agent_verdict(o: &Opts, home: &str) -> (Vec<String>, i32) {
    let (mine, ok) = local_age(o, &o.log, "", home);
    let mut rc = i32::from(!ok);
    if !o.peers {
        return (vec![mine], rc);
    }
    let mut mine = own_host(mine, ok);
    let roster = hosts::roster_text();
    if roster.trim_end_matches('\n').is_empty() {
        // No roster (no home-config checkout, no inventory, no group) checks no worker: say so
        // rather than pass green. A red here stays red; a green one reads as could-not-check.
        let group = fleet_base::var_or(
            "FLEET_HOSTS_GROUP",
            hosts::default_of("FLEET_HOSTS_GROUP").unwrap_or_default(),
        );
        let why = format!("no fleet roster ({group} in the home-config inventory), so no worker's store was checked");
        if rc == 0 {
            return (vec![mine, format!("unreadable: {why}")], 1);
        }
        return (vec![mine, format!("also: {why}")], rc);
    }
    let (red, quiet) = ask_peers(o, &roster);
    let mut lines: Vec<String> = red.iter().map(|r| format!("{RED_ON}{r}")).collect();
    if !red.is_empty() && !mine.starts_with(RED_ON) {
        // The Sentinel companion reads any line starting `unreadable:` as "could not check", which
        // would hide the red peer behind this machine's own unreadable log.
        mine = format!("this machine: {mine}");
        rc = 1;
    }
    lines.push(mine);
    if !quiet.is_empty() {
        lines.push(format!(
            "did not answer (fleet-liveness reports it): {}",
            quiet.join(" ")
        ));
    }
    (lines, rc)
}

/// What a red worker said: every verdict line that is not a current one, joined by `; `, else its
/// last line. Only verdict lines count: an ssh warning on stderr is not one.
fn red_text(out: &str) -> String {
    let out = out.trim_end_matches('\n');
    let verdict = |l: &str| {
        ["store sync", "notes store", "agent store", "unreadable:"]
            .iter()
            .any(|p| l.starts_with(p) || l.contains(&format!(": {p}")))
    };
    let bad: Vec<&str> = out
        .split('\n')
        .filter(|l| verdict(l) && !l.contains(" current: "))
        .collect();
    let bad = if bad.is_empty() {
        out.rsplit('\n').next().unwrap_or("").to_string()
    } else {
        bad.join("; ")
    };
    if bad.is_empty() {
        "store-sync-age failed there".into()
    } else {
        bad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_line_matches_as_grep_reads_it() {
        assert!(is_complete(
            "[2026-11-17 11:50:00] [h] COMPLETE: Sync finished"
        ));
        assert!(is_complete("[2026-11-17 11:50:00] [] COMPLETE:"));
        assert!(!is_complete("[2026-11-17 11:50:00] [h] ERROR: x COMPLETE:"));
        assert!(!is_complete("x[2026-11-17 11:50:00] [h] COMPLETE: y"));
        assert!(!is_complete("[2026-11-17T11:50:00] [h] COMPLETE: y"));
        assert!(!is_complete("[ 11:50:00] [h] COMPLETE: y"));
    }

    #[test]
    fn the_newest_complete_and_problem_lines_win() {
        let log = "[2026-11-17 08:00:00] [h] COMPLETE: a\n[2026-11-17 09:00:00] [h] SKIP: b\n[2026-11-17 10:00:00] [h] COMPLETE: c\n[2026-11-17 11:00:00] [h] ERROR: d\n";
        let (stamp, why) = newest(log);
        assert_eq!(stamp, Some("2026-11-17 10:00:00"));
        assert_eq!(why, Some("[2026-11-17 11:00:00] [h] ERROR: d"));
        assert_eq!(newest("nothing here\n"), (None, None));
    }

    #[test]
    fn a_days_commits_are_red_only_over_the_limit_and_still_running() {
        assert!(too_many(18_779, 900));
        assert!(!too_many(18_779, 300), "fixed: the last hour is quiet");
        assert!(!too_many(8_300, 900), "one busy hour");
    }

    #[test]
    fn a_problem_line_is_cut_to_200_bytes_on_a_character() {
        let long = format!("[t] [h] ERROR: {}", "e".repeat(300));
        assert_eq!(newest(&long).1.map(str::len), Some(200));
        assert_eq!(fleet_base::text::cut_bytes("a\u{e9}", 2), "a");
        assert_eq!(fleet_base::text::cut_bytes("abc", 9), "abc");
    }

    #[test]
    fn paths_split_as_dirname_and_bash_expansions_do() {
        assert_eq!(dirname("/a/b/sync.log"), "/a/b");
        assert_eq!(dirname("sync.log"), ".");
        assert_eq!(dirname("/sync.log"), "/");
        assert_eq!(dirname("a//b/"), "a");
    }

    #[test]
    fn the_age_line_says_current_or_stale_with_the_last_problem() {
        let (l, ok) = age_line("", "s", 10, "30", None);
        assert!(ok);
        assert_eq!(l, "store sync current: last COMPLETE 10 min ago (limit 30)");
        let (l, ok) = age_line(
            "notes ",
            "2026-11-17 10:00:00",
            120,
            "30",
            Some("[x] [h] ERROR: y"),
        );
        assert!(!ok);
        assert_eq!(l, "notes store sync stale: last COMPLETE 120 min ago at 2026-11-17 10:00:00 (limit 30); last problem: [x] [h] ERROR: y");
        assert!(age_line("", "s", 7, "007", None).1);
        assert!(!age_line("", "s", 7, "99999999999999999999", None).1);
    }

    #[test]
    fn a_red_worker_is_named_by_its_verdict_lines_not_an_ssh_warning() {
        let out = "Warning: Permanently added razer.\nstore sync stuck: a\nnotes store sync current: b\nnotes store sync stuck: c\n";
        assert_eq!(
            red_text(out),
            "store sync stuck: a; notes store sync stuck: c"
        );
        assert_eq!(
            red_text("store-sync-age: broken here\n"),
            "store-sync-age: broken here"
        );
        assert_eq!(red_text(""), "store-sync-age failed there");
        assert_eq!(red_text("x: unreadable: y"), "x: unreadable: y");
    }
}
