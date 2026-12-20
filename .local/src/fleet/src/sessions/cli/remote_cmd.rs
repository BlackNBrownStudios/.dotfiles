//! `remote-panel -- CACHE TTL PANEL_SECS`: every fleet worker's panel rows, one line each, read
//! in one walk of the roster (FLEET_HOSTS_JSON when the caller holds it, else `hosts::list`), less
//! this machine (FLEET_HOST). Each peer's `fleet-host-panel <name>` starts at once and each is read
//! in roster order; the ssh glue stays in fleet-hosts.sh, as `hosts.rs` says. A peer's exit code
//! decides its rows: 0 prints them; 3 prints them too and marks the pass blind
//! (`agent-panel@<host>` in CACHE/unreadable, `+` in CACHE/blind); any other drops them and writes
//! `{host, why}` to CACHE/silent. TTL is FLEET_PANEL_TTL and PANEL_SECS fleet-hosts.sh's
//! `_FH_PANEL_SECS`, named in a why. Every row read is published (`hosts::panel_publish`), each peer
//! not at 0 silent in it; a publish that fails says so on stderr and the op still exits 0. With
//! FLEET_SESSIONS_PROFILE set, each peer appends `remote@<host>\t<wall ms>\t<cpu ms>` there, as the
//! bash `prof` does.

use super::{only, words};
use crate::call::{emit, Call};
use crate::hosts;
use crate::json::Value;
use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

/// The exit code agent-panel's read gives for a read with a gap: its rows still print.
const GAP: i32 = 3; // mechanism: agent-panel's exit code, its README's contract

pub(super) fn op(c: &Call) -> Result<i32, String> {
    only(c, &[])?;
    let [cache, ttl, panel_secs] = words::<3>(c)?;
    let dir = Path::new(cache);
    let bin = crate::front::local()?.join("bin").join("fleet-host-panel");
    let me = std::env::var("FLEET_HOST").unwrap_or_default();
    let roster = roster();
    let roster_json = roster
        .iter()
        .map(Value::to_json)
        .collect::<Vec<_>>()
        .join("\n");
    let peers: Vec<String> = roster
        .iter()
        .map(|h| h.at("name").text())
        .filter(|n| !n.is_empty() && *n != me)
        .collect();
    let prof = std::env::var_os("FLEET_SESSIONS_PROFILE").filter(|p| !p.is_empty());
    let (mut all, mut quiet) = (String::new(), Vec::new());
    std::thread::scope(|s| {
        let started: Vec<_> = peers
            .iter()
            .map(|name| {
                let t0 = Instant::now();
                let child = crate::spawn(
                    Command::new(&bin)
                        .arg(name)
                        .env("FLEET_HOSTS_JSON", &roster_json)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped()),
                );
                // Each peer's rows drain on a thread of their own, so a full pipe never holds one
                // peer while an earlier one is read; the read ends when the peer closes its stdout.
                child.map(|mut ch| {
                    let mut out = ch.stdout.take();
                    let reader = s.spawn(move || {
                        let mut buf = Vec::new();
                        if let Some(o) = out.as_mut() {
                            let _ = o.read_to_end(&mut buf);
                        }
                        (buf, t0.elapsed())
                    });
                    (ch, reader)
                })
            })
            .collect();
        let mut cpu0 = children_cpu_ms();
        for (name, peer) in peers.iter().zip(started) {
            let read = match peer {
                Err(e) => Err(format!("could not start {}: {e}", bin.display())),
                Ok((mut ch, reader)) => {
                    let (buf, wall) = reader.join().unwrap_or_default();
                    // The waits run here alone, in roster order, so each one reaps one peer and the
                    // children's CPU this process gained since the last is that peer's.
                    let rc = ch.wait().map_or(127, |st| {
                        st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0))
                    });
                    let cpu1 = children_cpu_ms();
                    if let Some(p) = &prof {
                        profile(
                            Path::new(p),
                            name,
                            wall.as_millis(),
                            cpu1.saturating_sub(cpu0),
                        );
                    }
                    cpu0 = cpu1;
                    Ok((rc, String::from_utf8_lossy(&buf).into_owned()))
                }
            };
            let rows = match read {
                Ok((rc, rows)) => {
                    if rc == GAP {
                        append(dir, "unreadable", &format!("agent-panel@{name}"))?;
                        append(dir, "blind", "+")?;
                    }
                    if rc != 0 {
                        quiet.push(name.clone());
                    }
                    if rc == 0 || rc == GAP {
                        Ok(rows)
                    } else {
                        Err(why(rc, panel_secs))
                    }
                }
                Err(why) => {
                    quiet.push(name.clone());
                    Err(why)
                }
            };
            match rows {
                Ok(rows) => {
                    let rows = rows.trim_end_matches('\n');
                    if !rows.is_empty() {
                        emit(rows);
                        all.push_str(rows);
                        all.push('\n');
                    }
                }
                Err(why) => {
                    let line = Value::obj(vec![
                        ("host", Value::Str(name.clone())),
                        ("why", Value::Str(why)),
                    ]);
                    append(dir, "silent", &line.to_json())?;
                }
            }
        }
        Ok::<(), String>(())
    })?;
    if hosts::panel_publish(ttl, &all, &quiet).is_err() {
        eprintln!(
            "fleet-sessions: could not publish {}; readers ask the workers instead",
            hosts::panel_file().display()
        );
    }
    Ok(0)
}

/// The fleet roster: the caller's FLEET_HOSTS_JSON (fleet-hosts.sh's once-per-shell copy) when it
/// holds one, else read now.
fn roster() -> Vec<Value> {
    match std::env::var("FLEET_HOSTS_JSON") {
        Ok(text) => crate::json::values(&text),
        Err(_) => {
            let cfg = hosts::Cfg::from_env();
            hosts::list(&cfg, &cfg.group)
        }
    }
}

/// Why a peer that exited `rc` (not 0 or 3) shows no rows: ssh exits 255 when the host does not
/// answer, 124 is fleet_host_panel's timeout, and any other code is agent-panel's own failure.
fn why(rc: i32, panel_secs: &str) -> String {
    match rc {
        255 => "did not answer".to_string(),
        124 => format!("ran past {panel_secs}s"),
        rc => format!("ran agent-panel, which exited {rc}"),
    }
}

/// One line appended to the pass file `name` in `dir`.
fn append(dir: &Path, name: &str, line: &str) -> Result<(), String> {
    let f = dir.join(name);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&f)
        .and_then(|mut o| writeln!(o, "{line}"))
        .map_err(|e| format!("remote-panel: {}: {e}", f.display()))
}

/// This process's reaped children's user plus sys time in ms: cutime and cstime of /proc/self/stat,
/// in clock ticks of 10 ms (USER_HZ, 100 on Linux), as core.sh's `prof_cpu` reads them. 0 with no
/// /proc (the mac-mini).
fn children_cpu_ms() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // Fields 3 on follow the comm's ") ", which may itself hold a space; cutime and cstime are 16 and 17.
    let f: Vec<&str> = stat
        .rsplit_once(") ")
        .map_or("", |(_, r)| r)
        .split(' ')
        .collect();
    let tick = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    (tick(13) + tick(14)) * 10
}

/// The `prof` line for one peer, appended to the profile file; a write that fails drops it.
fn profile(p: &Path, host: &str, wall_ms: u128, cpu_ms: u64) {
    if let Ok(mut o) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
    {
        let _ = writeln!(o, "remote@{host}\t{wall_ms}\t{cpu_ms}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_peer_says_why_by_its_exit_code() {
        assert_eq!(why(255, "45"), "did not answer");
        assert_eq!(why(124, "45"), "ran past 45s");
        assert_eq!(why(127, "45"), "ran agent-panel, which exited 127");
    }
}
