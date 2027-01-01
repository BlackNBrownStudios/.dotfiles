//! session-snapshot: spin the fleet down for a planned reboot or upgrade, and back up after it.
//!
//!   session-snapshot down [--dry-run] ["<reason>"]   hold dispatch and this machine's runners, write the marker
//!   session-snapshot up [--dry-run]                  hand the reopens to the restore walk, undo what down set, clear the marker
//!   session-snapshot status                          the marker and what it holds, and what is still to reopen; rc 1 while down
//!
//! down sets only what is not already set and writes what it set into the marker, so up never
//! lifts a hold somebody else put up. Nothing is parked or killed: the reboot stops the sessions,
//! and `fleet-dispatch restore` reopens them from the pane record, in fleet-restore.service, not in
//! up. session-snapshot-up.service runs `up` at boot only while the marker exists. The inventory
//! half and the why: the session-snapshot skill.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const HELP: &str = "session-snapshot down [--dry-run] [\"<reason>\"]   hold dispatch and this machine's runners, write the marker
session-snapshot up [--dry-run]                  hand the reopens to the restore walk, undo what down set, clear the marker
session-snapshot status                          the marker and what it holds, and what is still to reopen; rc 1 while down";
// mechanism: a down or up waits this long on another before giving up; a reboot's up runs in seconds
const LOCK_WAIT: &str = "300";

fn say(text: &str) {
    eprintln!("session-snapshot: {text}");
}

fn marker() -> Result<PathBuf, String> {
    match fleet_base::env_set("AGENT_MAINTENANCE") {
        Some(m) => Ok(PathBuf::from(m)),
        None => agent_core::store_write_dir!("maintenance").map_err(|e| format!("{e:#}")),
    }
}

fn write_marker(m: &Path, reason: &str, since: &str, set: &[String]) -> std::io::Result<()> {
    if let Some(d) = m.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(
        m,
        format!("since: {since}\nreason: {reason}\nset: {}\n", set.join(" ")),
    )
}

/// The holds down sets, in order: dispatch first, so no session starts while the runners stop. The
/// runners hold is this machine's (runners.<host>): a reboot here leaves the other machines
/// running, and the fleet lease moves the singletons to one of them.
fn levers() -> [String; 2] {
    [
        "dispatch".into(),
        format!("runners.{}", fleet_store::hosts::short_name()),
    ]
}

/// The Claude conversations the pane records `files` hold, as `.panes[]? | select(.claude != "")`.
fn conversations(files: &[PathBuf]) -> usize {
    files
        .iter()
        .filter_map(|f| fleet_base::json::parse(&std::fs::read_to_string(f).ok()?))
        .flat_map(|v| {
            v.get("panes")
                .map(|p| p.items().to_vec())
                .unwrap_or_default()
        })
        .filter(|p| p.get("claude").and_then(|c| c.as_str()) != Some(""))
        .count()
}

/// The pane records: the live ones (what restore would reopen) or the lost ones (what the restore
/// walk has not reopened yet).
fn records(lost: bool) -> Vec<PathBuf> {
    let panes = agent_core::store::dispatch_dir().join("panes");
    agent_core::paths::files_named(&panes, |n| match lost {
        true => n.ends_with(".lost.json"),
        false => {
            n.ends_with(".json") && !n.ends_with(".lost.json") && !n.ends_with(".restored.json")
        }
    })
}

fn quiet(cmd: &mut Command) -> bool {
    fleet_base::status(cmd.stdout(Stdio::null())).is_ok_and(|s| s.success())
}

/// Lift one thing down set; false when the lever refused.
fn undo(word: &str) -> bool {
    match word.strip_suffix("-hold") {
        Some(r) => quiet(Command::new("agent-hold").args(["release", r])),
        None => true,
    }
}

fn status(m: &Path) -> i32 {
    let lost = conversations(&records(true));
    let down = std::fs::read_to_string(m).ok();
    match &down {
        None => println!("up: no planned reboot in progress"),
        Some(t) => {
            println!(
                "down since {}: {}",
                agent_core::line_value(t, "since"),
                agent_core::line_value(t, "reason")
            );
            println!("set by down: {}", agent_core::line_value(t, "set"));
            println!("undo with: session-snapshot up");
        }
    }
    if lost > 0 {
        println!("still to reopen here: {lost} conversation(s) on lost pane records (the restore walk, or by hand: fleet-dispatch restore)");
    }
    i32::from(down.is_some())
}

/// `down`'s arguments: whether it is a dry run, and the reason (the other words, "planned reboot" with none).
fn down_args(args: &[String]) -> Result<(bool, String), String> {
    let dry = args.iter().any(|a| a == "--dry-run");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--dry-run")
        .collect();
    match words.iter().find(|a| a.starts_with('-')) {
        Some(f) => Err(format!("down: unknown flag {f}")),
        None if words.is_empty() => Ok((dry, "planned reboot".to_string())),
        None => Ok((dry, words.join(" "))),
    }
}

fn down(m: &Path, args: &[String]) -> i32 {
    let (dry, reason) = match down_args(args) {
        Ok(a) => a,
        Err(e) => {
            say(&e);
            return 2;
        }
    };
    if m.exists() {
        status(m);
        return 0;
    }
    let why = format!("maintenance: {reason}");
    let Some(set) = hold_levers(dry, &why) else {
        return 1;
    };
    if dry {
        say(&format!(
            "would reopen {} conversation(s) at the next boot",
            conversations(&records(false))
        ));
        return 0;
    }
    // A record now, so the restore point holds the panes as they are at the moment of going down.
    if !quiet(
        Command::new("fleet-dispatch")
            .arg("record")
            .stderr(Stdio::null()),
    ) {
        say("fleet-dispatch record failed; the last minute's record stands");
    }
    if let Err(e) = write_marker(
        m,
        &reason,
        &fleet_base::clock::local_is(fleet_base::clock::now()),
        &set,
    ) {
        for w in &set {
            let _ = undo(w);
        }
        say(&format!(
            "down: cannot write {}: {e}; nothing left set",
            m.display()
        ));
        return 1;
    }
    let what = if set.is_empty() {
        "nothing new to set".to_string()
    } else {
        set.join(" ")
    };
    say(&format!(
        "down: {what}; {} conversation(s) will reopen at the next boot",
        conversations(&records(false))
    ));
    say("reboot when ready; not rebooting after all: session-snapshot up");
    0
}

/// Hold each lever not held already, as `<lever>-hold` words for the marker; None, with every hold
/// this set undone, when one could not be set.
fn hold_levers(dry: bool, why: &str) -> Option<Vec<String>> {
    let listed = fleet_base::output(Command::new("agent-hold").arg("list").stderr(Stdio::null()))
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut set: Vec<String> = Vec::new();
    for r in levers() {
        if listed.lines().any(|l| fleet_base::field(l, 0) == r) {
            say(&format!("{r} already held, left as it is"));
        } else if dry {
            say(&format!("would hold {r}: {why}"));
        } else if quiet(Command::new("agent-hold").args([
            "set",
            &r,
            "--by",
            "session-snapshot",
            "--kind",
            "resource",
            "--until",
            "+23 hours",
            why,
        ])) {
            set.push(format!("{r}-hold"));
        } else {
            for w in &set {
                let _ = undo(w);
            }
            say(&format!(
                "down: agent-hold set {r} failed; nothing left set"
            ));
            return None;
        }
    }
    Some(set)
}

/// The page's first part: the restore lines that say where the reopens went.
fn summary(restore: &str) -> String {
    let re = fleet_base::ere::Ere::new(
        r"handed [0-9]+ conversation|could not start fleet-restore|no lost server",
    );
    restore
        .lines()
        .filter(|l| re.is_match(l))
        .collect::<Vec<_>>()
        .join(";")
}

fn up(m: &Path, args: &[String]) -> i32 {
    let dry = match args.iter().find(|a| *a != "--dry-run") {
        Some(a) => {
            say(&format!("up: unknown argument {a}"));
            return 2;
        }
        None => !args.is_empty(),
    };
    let Ok(text) = std::fs::read_to_string(m) else {
        println!("up: no planned reboot in progress, nothing to do");
        return 0;
    };
    let (reason, since) = (
        agent_core::line_value(&text, "reason"),
        agent_core::line_value(&text, "since"),
    );
    let set: Vec<String> = agent_core::line_value(&text, "set")
        .split_whitespace()
        .map(String::from)
        .collect();
    if dry {
        let _ = fleet_base::status(Command::new("fleet-dispatch").args(["restore", "--dry-run"]));
        set.iter().for_each(|w| say(&format!("would undo {w}")));
        return 0;
    }
    // The reopens are handed to the restore walk in fleet-restore.service (`restore --defer`), never
    // walked here: each one waits on its claude, and on 2026-11-19 a walk in this unit reopened 12 of
    // 23 before its 600s start timeout killed up with both levers still set (ar-3601). So up reopens
    // none itself and returns in seconds. The order the hold kept, no pass starting new work into a
    // session still coming back, is kept by dispatch itself: its gate reads closed while the walk
    // runs (fleet-dispatch store hold-why), and a walk cut short is walked again by the minute record.
    let (reopened, restore) = restore_defer();
    let restore = restore.trim_end_matches('\n');
    println!("{restore}");
    // In reverse of down, so dispatch, set first, is released last, once the runners are back.
    let (undone, left): (Vec<String>, Vec<String>) = set.into_iter().rev().partition(|w| undo(w));
    // A lever that refused stays on the marker, so a rerun of up retries exactly it.
    let (mut rc, mut prio) = if reopened { (0, "low") } else { (1, "normal") };
    if left.is_empty() {
        let _ = std::fs::remove_file(m);
    } else {
        agent_core::files::report_write(m, write_marker(m, reason, since, &left));
        (rc, prio) = (1, "high");
    }
    page(reason, restore, &undone, &left, reopened, prio);
    let still = if left.is_empty() {
        String::new()
    } else {
        format!(", still set {}", left.join(" "))
    };
    say(&format!(
        "up: undone {}{still}",
        or(&undone.join(" "), "nothing")
    ));
    rc
}

/// `alt` for an empty `s`.
fn or(s: &str, alt: &str) -> String {
    if s.is_empty() { alt } else { s }.to_string()
}

/// `fleet-dispatch restore --defer`: whether it worked, and its stdout then stderr.
fn restore_defer() -> (bool, String) {
    match fleet_base::output(Command::new("fleet-dispatch").args(["restore", "--defer"])) {
        Ok(o) => (
            o.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        ),
        Err(e) => (false, format!("fleet-dispatch: {e}\n")),
    }
}

/// The back-up page: where the reopens went, what was undone, and what is left to do.
fn page(
    reason: &str,
    restore: &str,
    undone: &[String],
    left: &[String],
    reopened: bool,
    prio: &str,
) {
    let mut tail = String::new();
    if !left.is_empty() {
        tail += &format!(". Still set: {}, rerun session-snapshot up", left.join(" "));
    }
    if !reopened {
        tail += ". The walk did not start everywhere: fleet-dispatch restore";
    }
    // Reopened now is always 0: every conversation is left to the walk, which wakes the prompted ones in batches.
    tail += ". Reopened now: 0; what is still to reopen: session-snapshot status";
    let title = format!("back up after: {}", or(reason, "planned reboot"));
    let body = format!(
        "{}; undone: {}{tail}",
        or(&summary(restore), "restore printed nothing"),
        or(&undone.join(" "), "nothing")
    );
    if !fleet_base::status(Command::new("agent-notify").args(["-p", prio, "-t", &title, &body]))
        .is_ok_and(|s| s.success())
    {
        say("could not page");
    }
}

/// One down or up at a time on this machine. down reads the levers and writes the marker last, so
/// two overlapping downs each took the other's dispatch hold for somebody else's, and up never
/// lifted it (ar-3600). Machine-local like the levers, not beside the marker in the synced
/// ~/.agent, and not read from XDG_RUNTIME_DIR: a caller with a stripped env (ssh, cron) would lock
/// a different file. The fd is close-on-exec, so nothing down or up starts keeps holding it.
fn locked(verb: fn(&Path, &[String]) -> i32, m: &Path, args: &[String]) -> i32 {
    let lock = fleet_base::env_set("SESSION_SNAPSHOT_LOCK").map_or_else(
        || {
            PathBuf::from(format!(
                "/run/user/{}/session-snapshot.lock",
                agent_core::procmap::euid()
            ))
        },
        PathBuf::from,
    );
    let wait = fleet_base::var_or("SESSION_SNAPSHOT_LOCK_WAIT", LOCK_WAIT);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock);
    let held = file.and_then(|f| {
        agent_core::files::flock_within(
            f,
            agent_core::files::Mode::Exclusive,
            wait.parse().unwrap_or(0),
        )
    });
    match held {
        Ok(Some(_guard)) => verb(m, args),
        Ok(None) => {
            say(&format!(
                "another session-snapshot down or up still holds {} after {wait}s; nothing changed",
                lock.display()
            ));
            fleet_base::EX_TEMPFAIL
        }
        Err(e) => {
            say(&format!("cannot lock {}: {e}", lock.display()));
            1
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let verb = args.first().map(String::as_str).unwrap_or("");
    if matches!(verb, "" | "-h" | "--help" | "help") {
        println!("{HELP}");
        return 0;
    }
    let m = match marker() {
        Ok(m) => m,
        Err(e) => return fleet_base::die("session-snapshot", &e),
    };
    let rest = &args[1..];
    // A dry run changes nothing, so it previews without waiting on a running down or up.
    let dry = rest.iter().any(|a| a == "--dry-run");
    match verb {
        "down" if dry => down(&m, rest),
        "up" if dry => up(&m, rest),
        "down" => locked(down, &m, rest),
        "up" => locked(up, &m, rest),
        "status" => status(&m),
        v => {
            say(&format!("unknown verb: {v}"));
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_keeps_only_the_lines_that_say_where_the_reopens_went() {
        let r = "hub: walking\nrestore: handed 2 conversation(s) on 1 lost record(s)\nlab: no lost server\nother";
        assert_eq!(
            summary(r),
            "restore: handed 2 conversation(s) on 1 lost record(s);lab: no lost server"
        );
        assert_eq!(summary("nothing here"), "");
    }
}
