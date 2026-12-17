//! The queue lock: every taker passes `.gate` exclusively, then takes `.lock` shared (a read) or
//! exclusive (a write), and lets the gate go once in, so a waiting writer holds the gate and new
//! reads queue behind it (the rationale is the bash entry's, at LOCK_BUSY). Each wait is bounded;
//! a timeout appends one miss line naming every holder, waiter and opener of the two files.
//!
//! A bash writer's lock lives on its fd 8: the binary flocks that inherited descriptor, and an
//! flock belongs to the open file description, so the lock outlives this process exactly as it
//! outlived util-linux `flock -w N 8` before it.

use crate::clock;
use crate::json::quote;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// The miss log moves to `.1` past this size, so a timeout storm cannot grow it without bound.
const MISS_LOG_MAX: u64 = 1_048_576; // mechanism: the rotation size, no operator choice
/// A command line in a miss line is cut to this many bytes, as `cut -c1-300` cut it.
const CMDLINE_MAX: usize = 300; // mechanism: a display width

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Shared,
    Exclusive,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Gate,
    Lock,
}

/// Who takes the lock, and where a miss is written.
pub struct Taker {
    pub dir: PathBuf,
    /// Seconds each of the two waits may take.
    pub wait: u64,
    pub miss_log: PathBuf,
    /// The kernel's lock table (`/proc/locks`; a test's file).
    pub proc_locks: PathBuf,
    /// The command the miss line names (the bash entry's `$$`) and its caller (`$PPID`).
    pub cmd_pid: u32,
    pub caller_pid: u32,
}

pub enum Took {
    /// In: the lock file, holding the lock.
    Held(File),
    /// A wait ran out; the miss is written.
    Busy,
}

/// Flock `f` within `secs`. The flock blocks in a thread and this waits on its answer, so the
/// timeout is the channel's, with no polling. A wait that runs out leaves that thread blocked
/// until the process exits; the caller exits on Busy.
pub(crate) fn flock_within(f: File, mode: Mode, secs: u64) -> std::io::Result<Option<File>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = match mode {
            Mode::Shared => f.lock_shared(),
            Mode::Exclusive => f.lock(),
        };
        let _ = tx.send(r.map(|()| f));
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(r) => r.map(Some),
        Err(_) => Ok(None),
    }
}

/// Take the queue lock on `lock` (`<dir>/.lock`, opened by the caller: its own, or a bash's fd 8).
pub fn take(t: &Taker, lock: File, mode: Mode) -> std::io::Result<Took> {
    let gate = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(t.dir.join(".gate"))?;
    let Some(gate) = flock_within(gate, Mode::Exclusive, t.wait)? else {
        return miss(t, mode, Stage::Gate);
    };
    let Some(lock) = flock_within(lock, mode, t.wait)? else {
        drop(gate);
        return miss(t, mode, Stage::Lock);
    };
    drop(gate);
    Ok(Took::Held(lock))
}

fn miss(t: &Taker, mode: Mode, stage: Stage) -> std::io::Result<Took> {
    let me = [std::process::id(), std::os::unix::process::parent_id()];
    let _ = append_miss(&t.miss_log, &miss_line(t, mode, stage, &me));
    Ok(Took::Busy)
}

/// `/proc/<pid>/cmdline` with its NULs as spaces, each line cut to CMDLINE_MAX bytes; empty when
/// it cannot be read.
pub fn cmdline(pid: u32) -> String {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let text: Vec<u8> = raw.iter().map(|&b| if b == 0 { b' ' } else { b }).collect();
    let cut: Vec<&[u8]> = text
        .split(|&b| b == b'\n')
        .map(|l| &l[..l.len().min(CMDLINE_MAX)])
        .collect();
    let s = String::from_utf8_lossy(&cut.join(&b'\n')).into_owned();
    s.trim_end_matches('\n').to_string()
}

/// The kernel's locks on the inode `ino`, as `<name> holds|waits READ|WRITE <pid>`, from the
/// lock table's text. Matched on the inode alone: on btrfs the table gives the superblock's
/// device (00:24) where stat gives the subvolume's (ar-5560). `skip` pids (this taker) are left
/// out, so the line never names its own wait.
pub fn kernel_locks(table: &str, name: &str, ino: u64, skip: &[u32]) -> Vec<String> {
    let mut out = Vec::new();
    for line in table.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let o = usize::from(f.get(1) == Some(&"->"));
        let (Some(kind), Some(pid), Some(id)) = (f.get(3 + o), f.get(4 + o), f.get(5 + o)) else {
            continue;
        };
        let id: Vec<&str> = id.split(':').collect();
        let hit = id.len() == 3 && id[2].parse::<u64>().ok() == Some(ino);
        if hit && !pid.parse::<u32>().is_ok_and(|p| skip.contains(&p)) {
            out.push(format!(
                "{name} {} {kind} {pid}",
                if o == 1 { "waits" } else { "holds" }
            ));
        }
    }
    out
}

/// Every process but `skip` with one of `files` (name, (dev, inode)) open, as (name, pid), by
/// file then pid: the holder, the waiters and any child a holder started, since fd 8 is
/// inherited. What `fuser` printed, read from /proc.
pub fn openers(files: &[(&str, (u64, u64))], skip: &[u32]) -> Vec<(String, u32)> {
    let mut pids: Vec<u32> = fs::read_dir("/proc")
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    pids.sort_unstable();
    let mut out = Vec::new();
    for (name, id) in files {
        for &pid in pids.iter().filter(|p| !skip.contains(p)) {
            let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
                continue;
            };
            let open = fds
                .filter_map(|e| fs::metadata(e.ok()?.path()).ok())
                .any(|m| (m.dev(), m.ino()) == *id);
            if open {
                out.push((name.to_string(), pid));
            }
        }
    }
    out
}

/// The miss line: when, the mode and the wait that ran out, the taker and its caller, the
/// kernel's locks on .gate and .lock and every process with either open. Best effort: a part it
/// cannot read is left out.
pub fn miss_line(t: &Taker, mode: Mode, stage: Stage, skip: &[u32]) -> String {
    let table = fs::read_to_string(&t.proc_locks).unwrap_or_default();
    let mut locks = Vec::new();
    let mut ids = Vec::new();
    for name in [".gate", ".lock"] {
        if let Ok(m) = fs::metadata(t.dir.join(name)) {
            locks.extend(kernel_locks(&table, name, m.ino(), skip));
            ids.push((name, (m.dev(), m.ino())));
        }
    }
    let procs: Vec<String> = openers(&ids, skip)
        .into_iter()
        .map(|(f, p)| {
            format!(
                "{{\"file\":{},\"pid\":{p},\"cmd\":{}}}",
                quote(&f),
                quote(&cmdline(p))
            )
        })
        .collect();
    format!(
        "{{\"ts\":{},\"mode\":\"{}\",\"stage\":\"{}\",\"wait\":{},\"cmd\":{},\"caller\":{},\"locks\":[{}],\"procs\":[{}]}}",
        quote(&clock::utc_iso(clock::now())),
        if mode == Mode::Shared { "shared" } else { "exclusive" },
        if stage == Stage::Gate { "gate" } else { "lock" },
        t.wait,
        quote(&cmdline(t.cmd_pid)),
        quote(&cmdline(t.caller_pid)),
        locks.iter().map(|l| quote(l)).collect::<Vec<_>>().join(","),
        procs.join(",")
    )
}

/// Append one line to the miss log, first moving a log past MISS_LOG_MAX to `.1`.
pub fn append_miss(log: &Path, line: &str) -> std::io::Result<()> {
    if fs::metadata(log).is_ok_and(|m| m.is_file() && m.len() >= MISS_LOG_MAX) {
        let mut old = log.as_os_str().to_owned();
        old.push(".1");
        fs::rename(log, old)?;
    }
    let mut f = OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(f, "{line}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::test_util::Scratch;

    const TABLE: &str = "1: FLOCK  ADVISORY  WRITE 4242 00:24:77 0 EOF\n\
        1: -> FLOCK  ADVISORY  READ 4343 00:24:77 0 EOF\n\
        2: FLOCK  ADVISORY  READ 11 00:3b:78 0 EOF\n\
        3: -> FLOCK  ADVISORY  WRITE 99 00:24:77 0 EOF\n\
        garbage\n";

    #[test]
    fn kernel_locks_match_the_inode_and_skip_the_taker() {
        assert_eq!(
            kernel_locks(TABLE, ".lock", 77, &[99]),
            [".lock holds WRITE 4242", ".lock waits READ 4343"]
        );
        assert_eq!(
            kernel_locks(TABLE, ".gate", 78, &[]),
            [".gate holds READ 11"]
        );
        assert!(kernel_locks(TABLE, ".lock", 7, &[]).is_empty());
    }

    #[test]
    fn take_gets_a_free_lock_and_misses_a_held_one() {
        let s = Scratch::new("lock");
        let t = Taker {
            dir: s.0.clone(),
            wait: 1,
            miss_log: s.0.join("lock-miss.jsonl"),
            proc_locks: s.0.join("no-table"),
            cmd_pid: std::process::id(),
            caller_pid: std::os::unix::process::parent_id(),
        };
        let open = || File::create(s.0.join(".lock")).unwrap();
        let Took::Held(held) = take(&t, open(), Mode::Exclusive).unwrap() else {
            panic!("a free lock was busy");
        };
        assert!(matches!(
            take(&t, open(), Mode::Shared).unwrap(),
            Took::Busy
        ));
        drop(held);
        assert!(matches!(
            take(&t, open(), Mode::Shared).unwrap(),
            Took::Held(_)
        ));
        let log = fs::read_to_string(&t.miss_log).unwrap();
        let v = json::parse(log.trim()).unwrap();
        let got: Vec<_> = ["mode", "stage", "wait"]
            .iter()
            .map(|k| v.get(k).unwrap().text())
            .collect();
        assert_eq!(got, ["shared", "lock", "1"]);
        assert!(
            v.get("procs").unwrap().items().is_empty(),
            "this test process is the taker: {log}"
        );
    }

    #[test]
    fn append_miss_rotates_past_the_bound() {
        let s = Scratch::new("rotate");
        let log = s.0.join("lock-miss.jsonl");
        fs::write(&log, vec![b'x'; MISS_LOG_MAX as usize]).unwrap();
        append_miss(&log, "{}").unwrap();
        assert_eq!(
            fs::metadata(s.0.join("lock-miss.jsonl.1")).unwrap().len(),
            MISS_LOG_MAX
        );
        assert_eq!(fs::read_to_string(&log).unwrap(), "{}\n");
    }
}
