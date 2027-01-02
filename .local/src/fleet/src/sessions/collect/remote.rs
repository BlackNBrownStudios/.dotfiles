//! The worker rows of a pass: every fleet worker's panel rows, read in one walk of the roster
//! (FLEET_HOSTS_JSON when the caller holds it, else `hosts::list`), less this machine
//! (FLEET_HOST). Each peer's ssh call (`worker_rows::call`) starts at once and each is read in
//! roster order. A peer's exit code decides its
//! rows: 0 hands them on; 3 hands them on too and marks the pass blind (`agent-panel@<host>` in
//! CACHE/unreadable, `+` in CACHE/blind); any other drops them and writes `{host, why}` to
//! CACHE/silent. `panel_secs` bounds the read there, and is named in
//! a why. Every row read is published (`hosts::panel_publish`), each peer not at 0 silent in it; a
//! publish that fails says so on stderr and the walk goes on. With FLEET_SESSIONS_PROFILE set,
//! each peer appends `remote@<host>\t<wall ms>\t<cpu ms>` there, as `super::Prof` does, its CPU
//! the peer's own (wait4's rusage), since the row shards reap children of this process too.
//!
//! Each fleet worker's agent-panel lines (the walk is over the
//! home-config roster), each with the worker in `host` and its target as `<host>@<server>/<session>:<window>`. That
//! names no tmux server here, so a nudge or a set-option aimed at the row can never land on a local
//! session that shares its name, and item_of (items.rs) joins it to its queue item by session id alone. A worker
//! that does not answer (ssh exit 255), or whose agent-panel fails, adds no rows and is one
//! {host, why} line in CACHE/silent, which state.json carries as `silent` so the Sessions table says its rows are missing (dashboards.md
//! rule 6). It is not CACHE/unreadable: a laptop asleep is not this machine's sources blinking. It
//! runs beside the pass's row loop, so a gap goes straight to CACHE/blind as "+" (tick.rs keep_blind), never
//! through a row's blind mark, which names the row a shard is on.
//! The rows are also published (hosts.rs panel_publish) as worker-panel.json for PANEL_TTL_SECS:
//! the one read of the workers' sessions each minute, which agent-ask and agent-web read instead of
//! each asking every worker over ssh, with the workers that did not answer (or read with a gap) named
//! in `silent`, which a reader asks itself.

use super::append;
use crate::host_ssh::{Env, Guard};
use crate::hosts;
use crate::worker_rows::{self, GAP};
use fleet_base::json::Value;
use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::process::{Child, Command, Stdio};
use std::thread::{Scope, ScopedJoinHandle};
use std::time::{Duration, Instant};

/// Seconds the published rows (hosts.rs panel_publish, worker-panel.json) answer for: the one read
/// of the workers' sessions each minute, which agent-ask and agent-web read instead of each asking
/// every worker over ssh. It covers a pass's own timeout (fleet-state.service, 120s) and the next
/// minute's start.
const PANEL_TTL_SECS: &str = "180"; // mechanism: a pass's timeout plus the timer's minute

/// Every worker's rows, each peer's handed to `sink` as its read ends, in roster order. Why every
/// read starts at once: a slow or hung worker costs its own read, never the sum (two at the 45 s
/// guard were 90 s of a 120 s tick, ar-8456). Its answer is the CPU ms the peers spent.
pub(super) fn walk(
    dir: &Path,
    panel_secs: &str,
    sink: &mut dyn FnMut(&str),
) -> Result<u64, String> {
    let roster = hosts::roster();
    let me = hosts::this_host();
    let peers: Vec<String> = roster
        .iter()
        .map(|h| h.at("name").text())
        .filter(|n| !n.is_empty() && *n != me)
        .collect();
    let prof = std::env::var_os("FLEET_SESSIONS_PROFILE").filter(|p| !p.is_empty());
    let (mut all, mut quiet, mut cpu) = (String::new(), Vec::new(), 0);
    std::thread::scope(|s| {
        let started: Vec<_> = peers
            .iter()
            .map(|name| start(s, name, panel_secs, &roster))
            .collect();
        for (name, peer) in peers.iter().zip(started) {
            let read = match peer {
                Ok(peer) => Ok(reap(peer, name, &mut cpu, prof.as_deref().map(Path::new))),
                Err(why) => Err(why),
            };
            if !matches!(read, Ok((0, _))) {
                quiet.push(name.clone());
            }
            if let Some(rows) = settle(dir, name, read, panel_secs)? {
                let rows = rows.trim_end_matches('\n');
                if !rows.is_empty() {
                    sink(rows);
                    all.push_str(rows);
                    all.push('\n');
                }
            }
        }
        Ok::<(), String>(())
    })?;
    if hosts::panel_publish(PANEL_TTL_SECS, &all, &quiet).is_err() {
        eprintln!(
            "fleet-sessions: could not publish {}; readers ask the workers instead",
            hosts::panel_file().display()
        );
    }
    Ok(cpu)
}

/// A started peer: its read, the thread draining its rows to (rows, wall time), and the guard its exit
/// goes through.
type Peer<'s> = (Child, ScopedJoinHandle<'s, (Vec<u8>, Duration)>, Guard);

/// The call to `name`, found in the roster the caller holds, started. Its rows drain on a thread of
/// their own, so a full pipe never holds one peer while an earlier one is read; the read ends when
/// the peer closes its stdout.
fn start<'s>(
    s: &'s Scope<'s, '_>,
    name: &str,
    secs: &str,
    roster: &[Value],
) -> Result<Peer<'s>, String> {
    let (argv, guard) =
        worker_rows::call(name, secs, roster, &Env::from_env()).map_err(|rc| why(rc, secs))?;
    let t0 = Instant::now();
    let mut ch = fleet_base::spawn(
        Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .map_err(|e| format!("could not start {}: {e}", argv[0]))?;
    let mut out = ch.stdout.take();
    let reader = s.spawn(move || {
        let mut buf = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut buf);
        }
        (buf, t0.elapsed())
    });
    Ok((ch, reader, guard))
}

/// One peer's exit code and rows, once it ends, its CPU added to `cpu` and, with `prof` set, its
/// `prof` line written.
fn reap(peer: Peer<'_>, name: &str, cpu: &mut u64, prof: Option<&Path>) -> (i32, String) {
    let (ch, reader, guard) = peer;
    let (buf, wall) = reader.join().unwrap_or_default();
    let (rc, used) = wait_cpu(&ch).map_or((127, 0), |(st, used)| {
        (
            st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0)),
            used,
        )
    });
    // Its own wall time: the walk reads peers in turn, so the time until this read counts the others' too.
    let rc = guard.leave(rc, wall);
    if let Some(p) = prof {
        profile(p, name, wall.as_millis(), used);
    }
    *cpu += used;
    let rows: String = worker_rows::named(name, &String::from_utf8_lossy(&buf))
        .iter()
        .map(|r| r.to_json() + "\n")
        .collect();
    (rc, rows)
}

#[repr(C)]
struct Timeval {
    sec: std::os::raw::c_long,
    usec: std::os::raw::c_long,
}

/// struct rusage: the two times, then the 14 longs no reader here needs.
#[repr(C)]
struct Rusage {
    utime: Timeval,
    stime: Timeval,
    rest: [std::os::raw::c_long; 14],
}

unsafe extern "C" {
    fn wait4(pid: i32, status: *mut i32, options: i32, usage: *mut Rusage) -> i32;
}

/// Reap `ch` with wait4, so its user plus sys time (its own and its reaped children's) is its
/// own: the cutime of this process also counts what the row shards reap meanwhile.
fn wait_cpu(ch: &Child) -> Option<(ExitStatus, u64)> {
    let ms = |t: &Timeval| (t.sec as u64) * 1000 + (t.usec as u64) / 1000;
    loop {
        let mut status = 0;
        let mut ru = Rusage {
            utime: Timeval { sec: 0, usec: 0 },
            stime: Timeval { sec: 0, usec: 0 },
            rest: [0; 14],
        };
        // SAFETY: both pointers are to live locals of the types wait4 writes.
        let pid = unsafe { wait4(ch.id() as i32, &mut status, 0, &mut ru) };
        if pid > 0 {
            return Some((ExitStatus::from_raw(status), ms(&ru.utime) + ms(&ru.stime)));
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return None;
        }
    }
}

/// One peer's read into the pass files: its rows when they count (exit 0, or GAP, which also marks
/// the pass blind), else None and its `{host, why}` line in CACHE/silent.
fn settle(
    dir: &Path,
    name: &str,
    read: Result<(i32, String), String>,
    panel_secs: &str,
) -> Result<Option<String>, String> {
    let why = match read {
        Ok((0, rows)) => return Ok(Some(rows)),
        Ok((GAP, rows)) => {
            append(&dir.join("unreadable"), &format!("agent-panel@{name}"))?;
            append(&dir.join("blind"), "+")?;
            return Ok(Some(rows));
        }
        Ok((rc, _)) => why(rc, panel_secs),
        Err(why) => why,
    };
    let line = Value::obj(vec![
        ("host", Value::Str(name.to_string())),
        ("why", Value::Str(why)),
    ]);
    append(&dir.join("silent"), &line.to_json())?;
    Ok(None)
}

/// Why a peer that exited `rc` (not 0 or 3) shows no rows: ssh exits 255 when the host does not
/// answer, 124 is the call's timeout on the worker, and any other code is agent-panel's own failure.
fn why(rc: i32, panel_secs: &str) -> String {
    match rc {
        255 => "did not answer".to_string(),
        124 => format!("ran past {panel_secs}s"),
        rc => format!("ran agent-panel, which exited {rc}"),
    }
}

/// The `prof` line for one peer, appended to the profile file; a write that fails drops it.
fn profile(p: &Path, host: &str, wall_ms: u128, cpu_ms: u64) {
    // lossy: a profile line, no state.
    let _ = append(p, &format!("remote@{host}\t{wall_ms}\t{cpu_ms}"));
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

    /// Exit 3 is a read with a gap: its rows still count, so the code and the rows both reach `settle`.
    #[test]
    fn a_peers_exit_code_and_its_rows_named_by_host_both_come_back() {
        let roster =
            fleet_base::json::values("{\"name\":\"razer\",\"dest\":\"kb@razer\",\"port\":22}\n");
        let e = Env {
            deadline: 50,
            ..Env::default()
        };
        let (_, guard) = worker_rows::call("razer", "45", &roster, &e).unwrap();
        let ch = fleet_base::spawn(Command::new("sh").args(["-c", "exit 3"])).unwrap();
        let (rc, rows) = std::thread::scope(|s| {
            let read = s.spawn(|| {
                let out = b"{\"target\":\"lab/s1:1\"}\nnot a row\n".to_vec();
                (out, Duration::from_secs(1))
            });
            reap((ch, read, guard), "razer", &mut 0, None)
        });
        assert_eq!(rc, GAP);
        let rows = fleet_base::json::values(&rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].at("host").as_str(), Some("razer"));
        assert_eq!(rows[0].at("target").as_str(), Some("razer@lab/s1:1"));
    }

    /// A peer our deadline ended did not answer, and marks its worker, so the run's next read skips it;
    /// the worker's own 124, sooner than that, keeps its reason and marks nothing (ar-646).
    #[test]
    fn a_read_past_the_ssh_deadline_marks_its_worker_and_a_sooner_124_does_not() {
        let d = std::env::temp_dir().join(format!("remote-wedged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let roster =
            fleet_base::json::values("{\"name\":\"razer\",\"dest\":\"kb@razer\",\"port\":22}\n");
        let e = Env {
            deadline: 50,
            wedged_dir: Some(d.clone()),
            ..Env::default()
        };
        let read = |secs: u64| {
            let (_, guard) = worker_rows::call("razer", "45", &roster, &e).unwrap();
            let ch = fleet_base::spawn(Command::new("sh").args(["-c", "exit 124"])).unwrap();
            std::thread::scope(|s| {
                let wall = s.spawn(move || (Vec::new(), Duration::from_secs(secs)));
                reap((ch, wall, guard), "razer", &mut 0, None).0
            })
        };
        assert_eq!(read(45), 124);
        assert!(!d.join("kb@razer").exists());
        assert_eq!(read(50), 255);
        assert!(d.join("kb@razer").exists());
        assert!(worker_rows::call("razer", "45", &roster, &e).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
