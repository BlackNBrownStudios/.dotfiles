//! fleet-presence: is the human at a machine of the fleet? Unattended work reads it before
//! starting anything.
//!
//!   fleet-presence                         print "<here|away|unread> <minutes> <source>"
//!   fleet-presence desktop idle <seconds>  hypridle on-timeout: desktop input stopped <seconds> ago
//!   fleet-presence desktop active          hypridle on-resume
//!   fleet-presence publish                 write this machine's last input to the store (the timer)
//!
//! Away means no keypress in any tmux client and no desktop input for AWAY_AFTER_MIN, here or on
//! any machine that published to the store (presence/<host>, fleet-presence-publish.timer): the
//! human often sits at another machine than the one where dispatch reads this. Unread reads as
//! here. Why each source counts: the fleet-dispatch skill's references/pass.md, "Away".

use std::path::PathBuf;
use std::process::Command;

const TOOL: &str = "fleet-presence";
const HELP: &str =
    "fleet-presence                         print \"<here|away|unread> <minutes> <source>\"
fleet-presence desktop idle <seconds>  hypridle on-timeout: desktop input stopped <seconds> ago
fleet-presence desktop active          hypridle on-resume
fleet-presence publish                 write this machine's last input to the store (the timer)";
// This line is the one home: every reader (dispatch, agent-queue, machine-mode) runs this; the env wins, for a test.
// mechanism: an hour with no input reads away, the human's choice when it was a setting nobody changed (P4, ar-11760)
const AWAY_AFTER_MIN: &str = "60";
// A file is rewritten only when its input moved this far or its source changed, so an active human
// costs one store commit per machine per 5 minutes, small against AWAY_AFTER_MIN.
const PUBLISH_STEP_S: i64 = 300; // mechanism: the store write rate, bounded under AWAY_AFTER_MIN, no operator choice

/// The newest input at this machine.
#[derive(Debug, PartialEq)]
enum Local {
    None,
    Unread(String),
    At(i64, &'static str),
}

/// The epoch desktop input stopped; empty or absent means active. In the runtime dir, so a reboot
/// clears it: a stale time would read as away right after login.
fn idle_file() -> PathBuf {
    fleet_base::runtime_dir().join("fleet-desktop-idle")
}

/// One file per publishing machine, "<epoch> <source>", which store-sync carries to every peer.
fn report_dir() -> Result<PathBuf, String> {
    agent_core::store_write_dir!("presence").map_err(|e| format!("{e:#}"))
}

fn running(args: &[&str]) -> bool {
    fleet_base::output(Command::new("pgrep").args(args)).is_ok_and(|o| o.status.success())
}

/// The newest client keypress on any server, as an epoch. Named sockets only: list-clients never
/// starts a server, and a dead socket answers nothing.
fn tmux_activity() -> Option<i64> {
    let servers = agent_core::tmux::sockets().unwrap_or_default();
    servers
        .iter()
        .filter_map(|s| {
            let o = fleet_base::output(Command::new("tmux").args([
                "-L",
                s,
                "list-clients",
                "-F",
                "#{client_activity}",
            ]));
            o.ok()
        })
        .flat_map(|o| {
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.lines()
                .filter_map(|l| l.trim().parse().ok())
                .collect::<Vec<i64>>()
        })
        .max()
}

fn local_activity() -> Local {
    let desktop = if !running(&["-xi", "hyprland"]) {
        None
    } else if !running(&["-x", "hypridle"]) {
        return Local::Unread("hypridle".into());
    } else {
        let f = idle_file();
        match std::fs::read_to_string(&f).unwrap_or_default().trim_end() {
            "" => Some(fleet_base::clock::now()),
            t => match whole(t) {
                Some(n) => Some(n),
                None => return Local::Unread(f.display().to_string()),
            },
        }
    };
    match (tmux_activity(), desktop) {
        (Some(t), d) if t > d.unwrap_or(0) => Local::At(t, "tmux"),
        (_, Some(d)) => Local::At(d, "desktop"),
        _ => Local::None,
    }
}

/// A whole number written in digits alone, as `[[ $x =~ ^[0-9]+$ ]]` takes one.
fn whole(s: &str) -> Option<i64> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())?
}

/// "<epoch> <source>" read from a presence file, None when it is not one.
fn read_report(p: &std::path::Path) -> Option<(i64, String)> {
    let text = std::fs::read_to_string(p).ok()?;
    let mut w = text.lines().next()?.split_whitespace();
    let e = w.next()?;
    let src = w.collect::<Vec<_>>().join(" ");
    Some((whole(e)?, src))
}

/// "<epoch> <host>:<source>", one per machine that published to the store.
fn reported(dir: &std::path::Path) -> Vec<(i64, String)> {
    agent_core::paths::files_named(dir, |n| !n.starts_with('.'))
        .into_iter()
        .filter_map(|f| {
            let (e, src) = read_report(&f)?;
            Some((e, format!("{}:{src}", f.file_name()?.to_string_lossy())))
        })
        .collect()
}

/// The status line for the newest input `newest`, at `now`.
fn verdict(newest: Option<(i64, String)>, now: i64, away_after: &str) -> String {
    let Some((epoch, source)) = newest else {
        return "away - none".into();
    };
    let Some(away) = whole(away_after) else {
        return "unread - AWAY_AFTER_MIN is not a whole number".into();
    };
    let age = (now - epoch).max(0) / 60;
    format!(
        "{} {age} {source}",
        if age >= away { "away" } else { "here" }
    )
}

fn status(dir: &std::path::Path) -> i32 {
    let now = fleet_base::clock::now();
    let mut all = reported(dir);
    match local_activity() {
        Local::Unread(what) => {
            println!("unread - {what}");
            return 0;
        }
        Local::At(e, src) => all.push((e, src.to_string())),
        Local::None => {}
    }
    // sort -n | tail -n 1: the newest epoch, ties broken by the line's text
    let newest = all
        .into_iter()
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    println!(
        "{}",
        verdict(
            newest,
            now,
            &fleet_base::var_or("AWAY_AFTER_MIN", AWAY_AFTER_MIN)
        )
    );
    0
}

fn desktop(args: &[String]) -> i32 {
    let f = idle_file();
    let secs = args.get(1).and_then(|s| whole(s));
    let r = match (args.first().map(String::as_str), secs) {
        (Some("idle"), Some(secs)) => {
            std::fs::write(&f, format!("{}\n", fleet_base::clock::now() - secs))
        }
        (Some("idle"), None) => {
            return fleet_base::die(TOOL, "usage: fleet-presence desktop idle <seconds>")
        }
        (Some("active"), _) => std::fs::write(&f, ""),
        _ => {
            return fleet_base::die(
                TOOL,
                "usage: fleet-presence desktop idle <seconds> | desktop active",
            )
        }
    };
    match r {
        Ok(()) => 0,
        Err(e) => fleet_base::die(TOOL, &format!("{}: {e}", f.display())),
    }
}

/// A name a presence file may carry: no path separator, no leading dot.
fn host_ok(h: &str) -> bool {
    h.starts_with(|c: char| c.is_ascii_alphanumeric())
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// Write this machine's last input to presence/<host>, whole so a reader never sees half, and push
/// it. Every machine's clock is NTP-synced, so the epoch is read as written. Unread writes
/// nothing: written as input now it would pin the fleet to here for as long as this machine is on.
fn publish(dir: &std::path::Path) -> i32 {
    let (epoch, source) = match local_activity() {
        Local::None => return 0,
        Local::Unread(what) => {
            eprintln!("{TOOL}: {what} is unreadable here, so nothing was published");
            return 0;
        }
        Local::At(e, s) => (e, s),
    };
    let host = fleet_store::hosts::this_host();
    if !host_ok(&host) {
        return fleet_base::die(
            TOOL,
            &format!("this machine's name {host} cannot name a presence file"),
        );
    }
    let f = dir.join(&host);
    if let Some((old, src)) = read_report(&f) {
        if src == source && epoch - old < PUBLISH_STEP_S {
            return 0;
        }
    }
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|()| agent_core::files::replace(&f, format!("{epoch} {source}\n")))
    {
        return fleet_base::die(TOOL, &format!("cannot write {}: {e}", f.display()));
    }
    let pushed = fleet_base::status(Command::new("store-sync").args(["--now", "--bg"]));
    if !pushed.is_ok_and(|s| s.success()) {
        eprintln!(
            "{TOOL}: store-sync did not start, so {} reaches the other machines on its next sync",
            f.display()
        );
    }
    0
}

pub fn run(args: &[String]) -> i32 {
    let dir = match report_dir() {
        Ok(d) => d,
        Err(e) => return fleet_base::die(TOOL, &e),
    };
    match args.first().map(String::as_str) {
        None => status(&dir),
        Some("desktop") => desktop(&args[1..]),
        Some("publish") => publish(&dir),
        Some("-h" | "--help") => {
            println!("{HELP}");
            0
        }
        Some(v) => fleet_base::die(TOOL, &format!("unknown verb: {v} (desktop, publish)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdict_ages_in_whole_minutes_and_a_future_input_reads_now() {
        let at = |e| Some((e, "tmux".to_string()));
        assert_eq!(verdict(at(1000 - 59 * 60 - 59), 1000, "60"), "here 59 tmux");
        assert_eq!(verdict(at(1000 - 60 * 60), 1000, "60"), "away 60 tmux");
        assert_eq!(verdict(at(2000), 1000, "60"), "here 0 tmux");
        assert_eq!(verdict(None, 1000, "x"), "away - none");
        assert_eq!(
            verdict(at(1), 1000, "1h"),
            "unread - AWAY_AFTER_MIN is not a whole number"
        );
        assert_eq!(
            verdict(at(1), 1000, "+5"),
            "unread - AWAY_AFTER_MIN is not a whole number"
        );
    }

    #[test]
    fn a_host_name_is_one_file_name() {
        assert!(host_ok("cachyos-rog") && host_ok("mac.mini_2"));
        assert!(!host_ok("../x") && !host_ok(".hidden") && !host_ok("") && !host_ok("a/b"));
    }
}
