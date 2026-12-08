//! `agent-queue store <op> ...`: the store core, called by the bash entry's one-line wrappers
//! (lib/core.sh) until the verbs that call them are ported. Not a user verb.
//!
//! Exit: 0 done; 1 the op's own no (no such item); EX_TEMPFAIL the lock stayed busy (the miss is
//! written); EX_DATAERR one item in two active files; EX_USAGE a call the op does not know;
//! EX_IOERR a write that failed. A wrapper reads any exit but 1 and EX_TEMPFAIL as fatal.

use super::{lock, miss, store};
use crate::clock;
use std::fs::File;
use std::io::{BufRead, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

pub const EX_NO: i32 = 1; // mechanism: the exit contract the bash wrappers read
pub const EX_USAGE: i32 = 64; // mechanism: sysexits
pub const EX_DATAERR: i32 = 65; // mechanism: sysexits
pub const EX_IOERR: i32 = 74; // mechanism: sysexits
pub const EX_TEMPFAIL: i32 = 75; // mechanism: sysexits, LOCK_BUSY in the bash entry

/// A call's flags and words. Every flag but the switches takes one value; a repeated flag keeps
/// its last.
pub struct Call {
    pub op: String,
    pub words: Vec<String>,
    flags: Vec<(String, String)>,
}

const SWITCHES: [&str; 2] = ["--shared", "--held"];
/// The flags every wrapper passes, whatever the op reads of them.
const COMMON: [&str; 6] = [
    "--dir",
    "--wait",
    "--miss-log",
    "--proc-locks",
    "--cmd-pid",
    "--caller-pid",
];

/// A whole number written as digits alone, as `^[0-9]+$` reads one.
fn whole(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

impl Call {
    pub fn parse(args: &[String]) -> Result<Call, String> {
        let op = args.first().ok_or("store: no op")?.clone();
        let (mut words, mut flags) = (Vec::new(), Vec::new());
        let mut it = args[1..].iter();
        while let Some(a) = it.next() {
            if SWITCHES.contains(&a.as_str()) {
                flags.push((a.clone(), String::new()));
            } else if a.starts_with("--") {
                let v = it.next().ok_or(format!("{a} needs a value"))?;
                flags.push((a.clone(), v.clone()));
            } else {
                words.push(a.clone());
            }
        }
        Ok(Call { op, words, flags })
    }

    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Refuse a flag that is neither common nor one of `own`.
    fn only(&self, own: &[&str]) -> Result<(), String> {
        match self
            .flags
            .iter()
            .find(|(k, _)| !COMMON.contains(&k.as_str()) && !own.contains(&k.as_str()))
        {
            Some((k, _)) => Err(format!("{}: no flag {k}", self.op)),
            None => Ok(()),
        }
    }

    fn need(&self, name: &str) -> Result<&str, String> {
        self.flag(name).ok_or(format!("{} needs {name}", self.op))
    }

    fn word(&self, i: usize, what: &str) -> Result<&str, String> {
        self.words
            .get(i)
            .map(String::as_str)
            .ok_or(format!("{} needs {what}", self.op))
    }

    fn pid(&self, name: &str) -> Result<u32, String> {
        self.need(name)?
            .parse()
            .map_err(|_| format!("{name} is a pid"))
    }

    /// The taker a lock wait needs: the bash's dir, wait, logs and pids.
    fn taker(&self) -> Result<lock::Taker, String> {
        let raw = self.need("--wait")?;
        let wait = whole(raw).filter(|_| !raw.starts_with('0')).ok_or(format!(
            "AGENT_QUEUE_LOCK_WAIT is whole seconds, not '{raw}'"
        ))?;
        Ok(lock::Taker {
            dir: self.need("--dir")?.into(),
            wait,
            miss_log: self.need("--miss-log")?.into(),
            proc_locks: self.need("--proc-locks")?.into(),
            cmd_pid: self.pid("--cmd-pid")?,
            caller_pid: self.pid("--caller-pid")?,
        })
    }
}

/// Print each path on its own line; exit 0, or 1 when there is none.
fn paths(found: impl IntoIterator<Item = PathBuf>) -> i32 {
    let mut out = std::io::stdout().lock();
    let mut n = 0;
    for p in found {
        let _ = writeln!(out, "{}", p.display());
        n += 1;
    }
    if n == 0 {
        EX_NO
    } else {
        0
    }
}

/// `lock --fd N [--shared]`: take the lock on the bash's inherited descriptor N.
fn op_lock(c: &Call) -> Result<i32, String> {
    let t = c.taker()?;
    let fd: i32 = c
        .need("--fd")?
        .parse()
        .map_err(|_| "--fd is a descriptor number")?;
    // SAFETY: the bash wrapper opened fd N on <dir>/.lock for this call; closing this process's
    // copy on exit leaves the bash's, which keeps the lock.
    let f = unsafe { File::from_raw_fd(fd) };
    let mode = if c.flag("--shared").is_some() {
        lock::Mode::Shared
    } else {
        lock::Mode::Exclusive
    };
    match lock::take(&t, f, mode)
        .map_err(|e| format!("cannot take the queue lock in {}: {e}", t.dir.display()))?
    {
        lock::Took::Held(_) => Ok(0),
        lock::Took::Busy => Ok(busy_named(&t)),
    }
}

fn busy_named(t: &lock::Taker) -> i32 {
    eprintln!(
        "agent-queue: the queue is locked by another writer (who held it: {})",
        t.miss_log.display()
    );
    EX_TEMPFAIL
}

/// `find <slug> [any] [--held]`: the active item, or with `any` the latest done one. Two active
/// copies seen with no lock held may be one move caught mid-rename, so it looks again under the
/// shared lock before it calls them twins.
fn op_find(c: &Call) -> Result<i32, String> {
    let dir: PathBuf = c.need("--dir")?.into();
    let slug = c.word(0, "a slug")?;
    let mut copies = store::active_copies(&dir, slug);
    if copies.len() > 1 && c.flag("--held").is_none() {
        let t = c.taker()?;
        let f = File::create(dir.join(".lock"))
            .map_err(|e| format!("cannot open the queue lock in {}: {e}", dir.display()))?;
        match lock::take(&t, f, lock::Mode::Shared).map_err(|e| e.to_string())? {
            lock::Took::Held(held) => {
                copies = store::active_copies(&dir, slug);
                drop(held);
            }
            lock::Took::Busy => return Ok(busy_named(&t)),
        }
    }
    if copies.len() > 1 {
        let list: Vec<String> = copies.iter().map(|p| p.display().to_string()).collect();
        eprintln!(
            "agent-queue: {slug} is one item in {} active files: {}; nothing was written. Keep the copy that is right and delete the other, then run the command again",
            copies.len(),
            list.join(" ")
        );
        return Ok(EX_DATAERR);
    }
    if copies.is_empty() && c.words.get(1).map(String::as_str) == Some("any") {
        return Ok(paths(store::latest_done(&dir, slug)));
    }
    Ok(paths(copies))
}

/// `lock-miss --log L [--hours H] [--max N]`: the report line; exit 1 over the bound, 2 when the
/// log cannot be read. The window (1 hour) and bound (3) are the queue-lock-miss watch's, its one
/// caller (SENTINEL.md); no hour had a miss but 2026-11-18T11, which had 364.
fn op_lock_miss(c: &Call) -> Result<i32, String> {
    if !c.words.is_empty() || c.only(&["--log", "--hours", "--max"]).is_err() {
        return Err("usage: agent-queue lock-miss [--hours H] [--max N]".into());
    }
    let log = c.need("--log")?;
    let (hours, max) = (
        c.flag("--hours").unwrap_or("1"),
        c.flag("--max").unwrap_or("3"),
    );
    let (Some(h), Some(m)) = (whole(hours), whole(max)) else {
        return Err("lock-miss: --hours and --max are whole numbers".into());
    };
    let mut text = String::new();
    for f in [format!("{log}.1"), log.to_string()] {
        match std::fs::read(&f) {
            Ok(b) => text.push_str(&String::from_utf8_lossy(&b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                println!("unreadable: {log}");
                return Ok(2);
            }
        }
        text.push('\n');
    }
    let cut =
        clock::now().saturating_sub(i64::try_from(h).unwrap_or(i64::MAX).saturating_mul(3600));
    let r = miss::report(&text, &clock::utc_iso(cut));
    println!("{}", miss::line(&r, hours, max, log));
    Ok(i32::from(r.count as u64 > m))
}

fn op_move(c: &Call) -> Result<i32, String> {
    let dir: PathBuf = c.need("--dir")?.into();
    let (file, state) = (c.word(0, "a file")?, c.word(1, "a state")?);
    let day = clock::local_day(clock::now());
    match store::move_to(&dir, Path::new(file), state, &day) {
        Ok(p) => Ok(paths([p])),
        Err(e) => {
            eprintln!("agent-queue: cannot move {file} to {state}: {e}");
            Ok(EX_IOERR)
        }
    }
}

/// Run one store op; its exit code.
pub fn run(args: &[String]) -> i32 {
    // lock-miss is a user's verb: any bad call of it exits 1, as the bash verb's die did.
    let bad = if args.first().is_some_and(|a| a == "lock-miss") {
        EX_NO
    } else {
        EX_USAGE
    };
    let res = Call::parse(args).and_then(|c| {
        let dir = || c.need("--dir").map(PathBuf::from);
        let own: &[&str] = match c.op.as_str() {
            "lock" => &["--fd", "--shared"],
            "find" => &["--held"],
            _ => &[],
        };
        // lock-miss is a user's verb: it says its own usage.
        if c.op != "lock-miss" {
            c.only(own)?;
        }
        match c.op.as_str() {
            "lock" => op_lock(&c),
            "find" => op_find(&c),
            "latest-done" => Ok(paths(store::latest_done(&dir()?, c.word(0, "a slug")?))),
            "done-status" => Ok(store::done_status(&dir()?, c.word(0, "a slug")?).map_or(
                EX_NO,
                |s| {
                    println!("{s}");
                    0
                },
            )),
            "newest-done" => Ok(paths(store::newest_done(
                std::io::stdin()
                    .lock()
                    .lines()
                    .map_while(Result::ok)
                    .filter(|l| !l.is_empty())
                    .map(PathBuf::from),
            ))),
            "state" => {
                println!("{}", store::state_of(&dir()?, c.word(0, "a file")?));
                Ok(0)
            }
            "items" => {
                store::items_in(Path::new(c.word(0, "a state dir")?))
                    .into_iter()
                    .for_each(|p| println!("{}", p.display()));
                Ok(0)
            }
            "move" => op_move(&c),
            "lock-miss" => op_lock_miss(&c),
            op => Err(format!("store: no op {op}")),
        }
    });
    res.unwrap_or_else(|e| {
        eprintln!("agent-queue: {e}");
        bad
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: &str) -> Call {
        Call::parse(&args.split(' ').map(String::from).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn parse_keeps_words_switches_and_the_last_value() {
        let c = call("find a any --held --dir /q --dir /r");
        assert_eq!(
            (c.op.as_str(), c.words.clone()),
            ("find", vec!["a".to_string(), "any".to_string()])
        );
        assert_eq!(
            (c.flag("--held"), c.flag("--dir"), c.flag("--x")),
            (Some(""), Some("/r"), None)
        );
        assert!(Call::parse(&["find".into(), "--dir".into()]).is_err());
    }

    #[test]
    fn a_lock_wait_is_whole_seconds() {
        let base = "lock --dir /q --miss-log l --proc-locks p --cmd-pid 1 --caller-pid 2 --wait";
        for (wait, ok) in [
            ("10", true),
            ("1", true),
            ("0", false),
            ("010", false),
            ("1.5", false),
            ("x", false),
        ] {
            assert_eq!(
                call(&format!("{base} {wait}")).taker().is_ok(),
                ok,
                "{wait}"
            );
        }
    }

    #[test]
    fn a_bad_lock_miss_call_exits_1_and_a_bad_store_call_64() {
        let argv = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        for bad in [
            "lock-miss --hours",
            "lock-miss --hours x",
            "lock-miss --bogus 1",
            "lock-miss extra",
        ] {
            assert_eq!(run(&argv(bad)), EX_NO, "{bad}");
        }
        assert_eq!(run(&argv("find --dir")), EX_USAGE);
        assert_eq!(run(&argv("nope")), EX_USAGE);
    }
}
