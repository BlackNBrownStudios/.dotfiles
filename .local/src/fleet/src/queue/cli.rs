//! `agent-queue store <op> ...`: the store core, called by the bash entry's one-line wrappers
//! (lib/core.sh) until the verbs that call them are ported. Not a user verb.
//!
//! Exit: 0 done; 1 the op's own no (no such item); EX_TEMPFAIL the lock stayed busy (the miss is
//! written); EX_DATAERR one item in two active files; EX_USAGE a call the op does not know;
//! EX_IOERR a write that failed. A wrapper reads any exit but 1 and EX_TEMPFAIL as fatal.
//!
//! `accounts` and `account-name [DIR]` are the Claude accounts file (agent-core's account.rs) for
//! agent-queue's and fleet-dispatch's bash, which may call no tool but this one (shape-grow
//! coupling): `name US dir` a line, and the name of DIR (the dir itself, `default` for none).

use super::{
    addops, addstepops, admission, admitops, asks, briefops, cancel, close, closerows, gateops,
    hold, itemevent, items, lock, miss, outcome, owners, ownstamps, phaseresolve, planfile,
    planops, redclose, rowparent, setops, setrows, store, story, storyops, tags, takesops,
};
use crate::call::Call;
use crate::clock;
use agent_core::admission::Table;
use std::fs::File;
use std::io::{BufRead, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

pub const EX_NO: i32 = 1; // mechanism: the exit contract the bash wrappers read
pub use crate::call::EX_USAGE;
pub const EX_DATAERR: i32 = 65; // mechanism: sysexits
pub const EX_IOERR: i32 = 74; // mechanism: sysexits
pub use crate::call::EX_TEMPFAIL; // LOCK_BUSY in the bash entry

pub(crate) const SWITCHES: [&str; 10] = [
    "--shared",
    "--dry-run",
    "--held",
    "--board-gate",
    "--json",
    "--all",
    "--quiet",
    "--brief",
    "--bare",
    "--linked",
];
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
pub(crate) fn whole(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Refuse a flag the op does not read: the common ones, the hold world and its own.
pub(crate) fn only_world(c: &Call, own: &[&str]) -> Result<(), String> {
    let mut all: Vec<&str> = HOLD_WORLD.to_vec();
    all.extend(own);
    c.only(&all)
}

impl Call {
    /// Refuse a flag that is neither common nor one of `own`.
    pub(crate) fn only(&self, own: &[&str]) -> Result<(), String> {
        self.refuse_unless(|k| COMMON.contains(&k) || own.contains(&k))
    }

    /// None when `ops` does not list this call's op, else the `only` check of the flags it takes.
    pub(crate) fn owned(&self, ops: &[(&str, &[&str])]) -> Option<Result<(), String>> {
        let (_, own) = ops.iter().find(|(o, _)| *o == self.op)?;
        Some(self.only(own))
    }

    /// `owned`, then `run` once the flags pass: the whole entry of a module whose ops share one runner.
    pub(crate) fn route(
        &self,
        ops: &[(&str, &[&str])],
        run: fn(&Call) -> Result<i32, String>,
    ) -> Option<Result<i32, String>> {
        Some(self.owned(ops)?.and_then(|()| run(self)))
    }

    /// `owned` for ops that each say whether they read the hold world: its flags allowed too.
    pub(crate) fn owned_world(&self, ops: &[(&str, bool, &[&str])]) -> Option<Result<(), String>> {
        let (_, world, own) = ops.iter().find(|(o, _, _)| *o == self.op)?;
        Some(if *world {
            only_world(self, own)
        } else {
            self.only(own)
        })
    }

    pub(crate) fn need(&self, name: &str) -> Result<&str, String> {
        self.flag(name).ok_or(format!("{} needs {name}", self.op))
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

/// lock(): the queue's exclusive lock, taken in this process on its own `.lock` open (close-on-exec,
/// so no child keeps it), the dir made first. `Err(rc)` when the lock stayed busy, its miss written.
pub(super) fn take_exclusive(c: &Call, dir: &Path) -> Result<Result<File, i32>, String> {
    std::fs::create_dir_all(dir).map_err(|_| format!("cannot create {}", dir.display()))?;
    let t = c.taker()?;
    let f = File::create(dir.join(".lock"))
        .map_err(|_| format!("cannot open the queue lock in {}", dir.display()))?;
    Ok(
        match lock::take(&t, f, lock::Mode::Exclusive)
            .map_err(|e| format!("cannot take the queue lock in {}: {e}", dir.display()))?
        {
            lock::Took::Held(held) => Ok(held),
            lock::Took::Busy => Err(busy_named(&t)),
        },
    )
}

fn busy_named(t: &lock::Taker) -> i32 {
    eprintln!(
        "agent-queue: the queue is locked by another writer (who held it: {})",
        t.miss_log.display()
    );
    EX_TEMPFAIL
}

/// `read` under the shared queue lock, taken and let go here, unless the caller holds one
/// (`--held`) or there is no queue yet (lock_read's rule). `Err` is the exit for a lock that stayed
/// busy, its miss written.
pub(crate) fn read_shared<T>(
    c: &Call,
    dir: &Path,
    read: impl FnOnce() -> T,
) -> Result<Result<T, i32>, String> {
    read_shared_with(c, dir, |_| read())
}

/// `read_shared`, its reader handed `release`, which lets the lock go early (a no-op when none is
/// held): the listing's active files are read under the lock, done/ after it (ar-5532).
pub(crate) fn read_shared_with<T>(
    c: &Call,
    dir: &Path,
    read: impl FnOnce(&dyn Fn()) -> T,
) -> Result<Result<T, i32>, String> {
    if c.flag("--held").is_some() || !dir.is_dir() {
        return Ok(Ok(read(&|| {})));
    }
    let t = c.taker()?;
    let f = File::create(dir.join(".lock"))
        .map_err(|e| format!("cannot open the queue lock in {}: {e}", dir.display()))?;
    Ok(
        match lock::take(&t, f, lock::Mode::Shared).map_err(|e| e.to_string())? {
            lock::Took::Held(held) => {
                let held = std::cell::RefCell::new(Some(held));
                Ok(read(&|| drop(held.borrow_mut().take())))
            }
            lock::Took::Busy => Err(busy_named(&t)),
        },
    )
}

/// The active copies of `slug`. Two seen with no lock held may be one move caught mid-rename, so it
/// looks again under the shared lock; `Err(rc)` when that lock stayed busy.
pub(super) fn active_checked(
    c: &Call,
    dir: &Path,
    slug: &str,
) -> Result<Result<Vec<PathBuf>, i32>, String> {
    let copies = store::active_copies(dir, slug);
    if copies.len() > 1 {
        return read_shared(c, dir, || store::active_copies(dir, slug));
    }
    Ok(Ok(copies))
}

/// What stops a command that finds one item in more than one active file.
pub(super) fn twins(slug: &str, copies: &[PathBuf]) -> String {
    let list: Vec<String> = copies.iter().map(|p| p.display().to_string()).collect();
    format!(
        "{slug} is one item in {} active files: {}; nothing was written. Keep the copy that is right and delete the other, then run the command again",
        copies.len(),
        list.join(" ")
    )
}

/// `find <slug> [any [--sid <id>]] [--held]`: the active item, or with `any` the latest done one.
/// With `--sid`, an active copy that does not name `<id>` on `sessions:` gives way to the latest done
/// copy that does: the session's run landed and the item was promoted again (ar-10353). Two active
/// copies seen with no lock held may be one move caught mid-rename, so it looks again under the
/// shared lock before it calls them twins.
fn op_find(c: &Call) -> Result<i32, String> {
    let dir: PathBuf = c.need("--dir")?.into();
    let slug = c.word(0, "a slug")?;
    let any = c.words.get(1).map(String::as_str) == Some("any");
    let sid = c.flag("--sid");
    if sid.is_some() && !any {
        return Err("find: --sid is for find <slug> any".into());
    }
    Ok(match find_item(c, &dir, slug, any, sid)? {
        Ok(f) => paths(f),
        Err(rc) => rc,
    })
}

/// The item file `find` names: the active copy of `slug`, or with `any` the latest done one; with `sid`
/// an active copy that does not name it gives way to the latest done one that does. `Err(rc)` is the
/// exit of a lock that stayed busy or of twins (said on stderr); an `Ok(None)` is no file.
pub(super) fn find_item(
    c: &Call,
    dir: &Path,
    slug: &str,
    any: bool,
    sid: Option<&str>,
) -> Result<Result<Option<PathBuf>, i32>, String> {
    let copies = match active_checked(c, dir, slug)? {
        Ok(copies) => copies,
        Err(busy) => return Ok(Err(busy)),
    };
    if copies.len() > 1 {
        eprintln!("agent-queue: {}", twins(slug, &copies));
        return Ok(Err(EX_DATAERR));
    }
    if let Some(sid) = sid {
        if !copies.first().is_some_and(|f| store::names_sid(f, sid)) {
            if let Some(f) = store::latest_done_of(dir, slug, sid) {
                return Ok(Ok(Some(f)));
            }
        }
    }
    if copies.is_empty() && any {
        return Ok(Ok(store::latest_done(dir, slug)));
    }
    Ok(Ok(copies.into_iter().next()))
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

/// The asks root a gate op reads: `--asks`.
fn asks_root(c: &Call) -> Result<PathBuf, String> {
    Ok(c.need("--asks")?.into())
}

/// The asks root and agent-ask a gate op reads: `--asks` and `--ask-bin`.
fn ask_world(c: &Call) -> Result<(PathBuf, String), String> {
    Ok((asks_root(c)?, c.need("--ask-bin")?.to_string()))
}

/// Print the lines of `v`, one each.
fn lines(v: &[String]) {
    let mut out = std::io::stdout().lock();
    for l in v {
        let _ = writeln!(out, "{l}");
    }
}

/// `ask-pending <id>[=<option>[+<option>]]`: why the ask still holds an item, empty once released.
fn op_ask_pending(c: &Call) -> Result<i32, String> {
    let (root, bin) = ask_world(c)?;
    let names = |id: &str| asks::answer_names(&bin, &root, id);
    println!(
        "{}",
        asks::pending(
            Some(&root),
            &agent_core::sheet_rows::notes_dir(),
            c.word(0, "an ask spec")?,
            &names
        )
    );
    Ok(0)
}

/// An ask's options for the tag ops: none for an id with no ask.
pub(crate) fn options_of(root: &Path, id: &str) -> Vec<String> {
    asks::read(root, id)
        .map(|a| asks::options(&a))
        .unwrap_or_default()
}

/// `gate-queue-tag <board tag>`: the queue tags that gate means; exit 1 when it is no gate.
fn op_gate_queue_tag(c: &Call) -> Result<i32, String> {
    let root = asks_root(c)?;
    let options = |id: &str| options_of(&root, id);
    Ok(match tags::queue_tag(c.word(0, "a board tag")?, &options) {
        Some(q) => {
            println!("{q}");
            0
        }
        None => EX_NO,
    })
}

/// `gate-board-tag <queue tag> [--day D]`: that hold's board gate tag; exit 1 when it has none.
fn op_gate_board_tag(c: &Call) -> Result<i32, String> {
    Ok(
        match tags::board_tag(c.word(0, "a queue tag")?, c.flag("--day")) {
            Some(b) => {
                println!("{b}");
                0
            }
            None => EX_NO,
        },
    )
}

/// `pull-ok --signals a,b`: exit 0 when one of those signals names an active exemption.
fn op_pull_ok(c: &Call) -> Result<i32, String> {
    let sig: Vec<&str> = c
        .need("--signals")?
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    if sig.is_empty() {
        return Ok(EX_NO);
    }
    match admission::pull_ok(&Table::load_or_none(), &sig) {
        Some(ok) => Ok(i32::from(!ok)),
        None => Err(format!("pull-ok: no such signal in {}", sig.join(","))),
    }
}

/// `admission-exempt <id>`: exit 0 when the row exists and is active; an unreadable table says so
/// and exempts nothing.
fn op_admission_exempt(c: &Call) -> Result<i32, String> {
    let id = c.word(0, "a row id")?;
    Ok(i32::from(!Table::load_or_none().on(id)))
}

/// `admission-rows`: the table, a tab line a row; exit 1 with why when it cannot be read.
fn op_admission_rows(_: &Call) -> Result<i32, String> {
    match Table::load() {
        Ok(t) => {
            lines(&t.listing());
            Ok(0)
        }
        Err(e) => {
            eprintln!("agent-queue: {e}");
            Ok(EX_NO)
        }
    }
}

/// `owners --kind <k> --value <v> [--self <slug>] [--own-plan <file>]`: live_owner, one
/// `<slug>\t<state>\t<session>` per active item that owns the value; none is exit 0 with no line.
/// It reads under the shared lock unless `--held`.
fn op_owners(c: &Call) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let items = match read_shared(c, dir, || owners::active_items(dir))? {
        Ok(items) => items,
        Err(busy) => return Ok(busy),
    };
    let q = owners::Ask {
        kind: c.need("--kind")?,
        value: c.need("--value")?,
        me: c.flag("--self").unwrap_or(""),
        own_plan: c.flag("--own-plan").unwrap_or(""),
    };
    let found = owners::owners(&items, &q)?;
    lines(
        &found
            .iter()
            .map(|it| format!("{}\t{}\t{}", it.slug, it.state, it.session))
            .collect::<Vec<_>>(),
    );
    Ok(0)
}

/// `overlaps [--self "<slug> ..."] [--own-plan <file>] <row id>...`: cmd_overlaps' listing.
fn op_overlaps(c: &Call) -> Result<i32, String> {
    if c.words.is_empty() {
        return Err("overlaps needs a row id".into());
    }
    let dir = Path::new(c.need("--dir")?);
    let items = match read_shared(c, dir, || owners::active_items(dir))? {
        Ok(items) => items,
        Err(busy) => return Ok(busy),
    };
    let me: Vec<&str> = c
        .flag("--self")
        .unwrap_or("")
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect();
    let ids: Vec<&str> = c.words.iter().map(String::as_str).collect();
    lines(&owners::overlaps(
        &items,
        &me,
        c.flag("--own-plan").unwrap_or(""),
        &ids,
    ));
    Ok(0)
}

/// The world a hold op reads (hold::World), every flag of it passed by the bash `hold_store`.
pub(crate) const HOLD_WORLD: [&str; 11] = [
    "--asks",
    "--ask-bin",
    "--hold-bin",
    "--presence",
    "--schedules",
    "--pr-cache",
    "--pr-ttl",
    "--desk-start-min",
    "--prio-words",
    "--glue",
    "--now",
];

pub(crate) fn hold_world(c: &Call) -> Result<hold::World, String> {
    let num = |name: &str| -> Result<i64, String> {
        whole(c.need(name)?)
            .map(|n| n as i64)
            .ok_or(format!("{name} is a whole number"))
    };
    Ok(hold::World {
        dir: c.need("--dir")?.into(),
        asks: asks_root(c)?,
        ask_bin: c.need("--ask-bin")?.into(),
        hold_bin: c.need("--hold-bin")?.into(),
        presence: c.need("--presence")?.into(),
        schedules: c.need("--schedules")?.into(),
        pr_cache: c.need("--pr-cache")?.into(),
        pr_ttl: num("--pr-ttl")?,
        desk_start_min: num("--desk-start-min")?,
        prio_words: c
            .need("--prio-words")?
            .split_whitespace()
            .map(String::from)
            .collect(),
        now: c.flag("--now").map(String::from),
        glue: c.need("--glue")?.into(),
    })
}

/// `hold-for`: one record a line on stdin, `<after>\x1f<tags>\x1f<file>\x1f<item file>`, each
/// answered `<hold>\x1f<1 when dead>\x1f<stacks>\x1e` in order (a hold may span lines). One
/// evaluation answers them all, so a listing reads each probe once.
fn op_hold_for(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let mut e = hold::Eval::new(&w).cache_rbw();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| format!("hold-for: stdin: {e}"))?;
        let mut f = line.split('\x1f');
        let mut next = || f.next().unwrap_or("");
        let (after, tags, file, dep) = (next(), next(), next(), next());
        let h = e.hold(after, tags, file, dep, false);
        let dead = if h.dead { "1" } else { "" };
        let _ = write!(out, "{}\x1f{dead}\x1f{}\x1e", h.why, h.stack);
    }
    Ok(0)
}

/// `pr-state <ref>`: the PR's state (pr_state), empty when its forge cannot say. `pr-state-now
/// <ref>`: the same for a proof of a merge, read past a cached OPEN (pr_state_now).
fn op_pr_state(c: &Call, now: bool) -> Result<i32, String> {
    let w = hold_world(c)?;
    let r = c.word(0, "a PR ref")?;
    let mut e = hold::Eval::new(&w);
    let state = if now {
        e.pr_state_now(r)
    } else {
        e.pr_state(r)
    };
    println!("{state}");
    Ok(0)
}

/// `hold-pending <resource> [<names>]`: who holds that agent-hold resource and why, nothing once
/// it is free or grants one of `<names>`.
fn op_hold_pending(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let names = c.words.get(1).map_or("", String::as_str);
    let why = hold::Eval::new(&w).hold_pending(c.word(0, "a resource")?, names);
    if !why.is_empty() {
        println!("{why}");
    }
    Ok(0)
}

/// `grant-names <item file>`: the names an agent-hold grant can give that item. With no file, one
/// board row a line on stdin, `<id>\x1f<its text>`, each answered `<id>\x1f<names>` (gate_grants).
fn op_grant_names(c: &Call) -> Result<i32, String> {
    if let Some(f) = c.words.first() {
        println!("{}", hold::item_grant_names(f));
        return Ok(0);
    }
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| format!("grant-names: stdin: {e}"))?;
        let (id, text) = line.split_once('\x1f').unwrap_or((&line, ""));
        let _ = writeln!(out, "{id}\x1f{}", hold::grant_names(id, text, ""));
    }
    Ok(0)
}

/// The flags beyond the common ones that an op reads.
fn own_flags(op: &str) -> &'static [&'static str] {
    match op {
        "lock" => &["--fd", "--shared"],
        "find" => &["--held", "--sid"],
        "ask-pending" => &["--asks", "--ask-bin"],
        "gate-queue-tag" => &["--asks"],
        "gate-board-tag" => &["--day"],
        "pull-ok" => &["--signals"],
        "owners" => &["--kind", "--value", "--self", "--own-plan", "--held"],
        "overlaps" => &["--self", "--own-plan", "--held"],
        "hold-for" | "pr-state" | "pr-state-now" | "hold-pending" => &HOLD_WORLD,
        "row-last-done" => &["--row"],
        _ => &[],
    }
}

/// The ops that read the queue's own files.
fn queue_op(c: &Call) -> Result<i32, String> {
    let dir = || c.need("--dir").map(PathBuf::from);
    match c.op.as_str() {
        "lock" => op_lock(c),
        "find" => op_find(c),
        "latest-done" => Ok(paths(store::latest_done(&dir()?, c.word(0, "a slug")?))),
        "done-status" => Ok(
            store::done_status(&dir()?, c.word(0, "a slug")?).map_or(EX_NO, |s| {
                println!("{s}");
                0
            }),
        ),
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
        "move" => op_move(c),
        "lock-miss" => op_lock_miss(c),
        "owners" => op_owners(c),
        "overlaps" => op_overlaps(c),
        "row-last-done" => Ok(paths(owners::row_last_done(&dir()?, c.need("--row")?))),
        "accounts" if c.words.is_empty() => {
            print!(
                "{}",
                crate::acct::accounts::accounts_lines(&agent_core::account::load())
            );
            Ok(0)
        }
        "account-name" if c.words.len() <= 1 => {
            let dir = c.words.first().map_or("", String::as_str);
            println!(
                "{}",
                agent_core::account::name_of(dir, &agent_core::account::load())
            );
            Ok(0)
        }
        op @ ("accounts" | "account-name") => Err(format!("store: {op}: too many words")),
        op => Err(format!("store: no op {op}")),
    }
}

/// The ops that decide a gate: ask state, hold tags, intake admission.
fn gate_op(c: &Call) -> Option<Result<i32, String>> {
    Some(match c.op.as_str() {
        "ask-pending" => op_ask_pending(c),
        "hold-for" => op_hold_for(c),
        "pr-state" => op_pr_state(c, false),
        "pr-state-now" => op_pr_state(c, true),
        "hold-pending" => op_hold_pending(c),
        "grant-names" => op_grant_names(c),
        "ask-dead" => c.word(0, "an answer").map(|w| i32::from(!asks::dead(w))),
        "gate-queue-tag" => op_gate_queue_tag(c),
        "gate-board-tag" => op_gate_board_tag(c),
        "pull-ok" => op_pull_ok(c),
        "admission-exempt" => op_admission_exempt(c),
        "admission-rows" => op_admission_rows(c),
        _ => return None,
    })
}

/// An op module that runs on the board notes: None when `ops` does not list the call's op, else its
/// flags checked and `run` on the real notes.
fn noted(
    c: &Call,
    ops: &[(&str, &[&str])],
    run: fn(&Call, &dyn story::Notes) -> Result<i32, String>,
) -> Option<Result<i32, String>> {
    Some(c.owned(ops)?.and_then(|()| run(c, &story::Real)))
}

/// Run one store op; its exit code.
pub fn run(args: &[String]) -> i32 {
    // lock-miss is a user's verb: any bad call of it exits 1, as the bash verb's die did.
    let bad = if args.first().is_some_and(|a| a == "lock-miss") {
        EX_NO
    } else {
        EX_USAGE
    };
    let res = Call::parse(args, &SWITCHES).and_then(|c| {
        // An op module checks its own flags.
        if let Some(r) = gateops::op(&c)
            .or_else(|| admitops::op(&c))
            .or_else(|| addops::op(&c))
            .or_else(|| addstepops::op(&c))
            .or_else(|| itemevent::op(&c))
            .or_else(|| items::op(&c))
            .or_else(|| noted(&c, &storyops::OPS, storyops::run))
            .or_else(|| noted(&c, &setrows::OPS, setrows::run))
            .or_else(|| noted(&c, &takesops::OPS, takesops::run))
            .or_else(|| briefops::op(&c))
            .or_else(|| c.route(&cancel::OPS, cancel::run))
            .or_else(|| c.route(&planops::OPS, planops::run))
            .or_else(|| noted(&c, &planfile::OPS, planfile::run))
            .or_else(|| c.route(&phaseresolve::OPS, phaseresolve::run))
            .or_else(|| c.route(&outcome::OPS, outcome::run))
            .or_else(|| c.route(&close::OPS, close::run))
            .or_else(|| c.route(&ownstamps::OPS, ownstamps::run))
            .or_else(|| setops::op(&c))
            .or_else(|| noted(&c, &rowparent::OPS, rowparent::run))
            .or_else(|| noted(&c, &closerows::OPS, closerows::run))
            .or_else(|| c.route(&redclose::OPS, redclose::run))
        {
            return r;
        }
        // lock-miss is a user's verb: it says its own usage.
        if c.op != "lock-miss" {
            c.only(own_flags(&c.op))?;
        }
        gate_op(&c).unwrap_or_else(|| queue_op(&c))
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
        Call::parse(
            &args.split(' ').map(String::from).collect::<Vec<_>>(),
            &SWITCHES,
        )
        .unwrap()
    }

    /// The exit of `agent-queue store <args>` over the queue in `dir`, as a wrapper calls it.
    fn exit(dir: &Path, args: &[&str]) -> i32 {
        let mut v: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        v.extend(["--dir".into(), dir.display().to_string()]);
        run(&v)
    }

    #[test]
    fn the_owner_ops_keep_the_exit_contract_store_rc_reads() {
        let s = crate::test_util::Scratch::new("cli-owners");
        let d = &s.0;
        crate::test_util::write(&d.join("queued/1-a.md"), "slug: a\nrow: ar:ar-1\n---\nt\n");
        let empty = ["--self", "", "--own-plan", "", "--held"];
        let owners = |kind: &str, value: &str| {
            let mut a = vec!["owners", "--kind", kind, "--value", value];
            a.extend(empty);
            exit(d, &a)
        };
        assert_eq!(
            owners("row", "ar:ar-1"),
            0,
            "empty --self and --own-plan are values"
        );
        assert_eq!(owners("row", "--odd"), 0, "a value is never read as a flag");
        assert_eq!(
            owners("nope", "x"),
            EX_USAGE,
            "an unknown kind is fatal, never a quiet no"
        );
        assert_eq!(exit(d, &["overlaps", "--held", "ar-1"]), 0);
        assert_eq!(exit(d, &["overlaps", "--held"]), EX_USAGE);
        assert_eq!(exit(d, &["row-last-done", "--row", "ar:ar-1"]), EX_NO);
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
        assert!(Call::parse(&["find".into(), "--dir".into()], &SWITCHES).is_err());
    }

    #[test]
    fn the_board_gate_is_a_switch_and_never_swallows_the_next_flag() {
        let c = call("check-tags hold:x --board-gate --asks /a --ask-bin b");
        assert_eq!(c.words, ["hold:x"]);
        assert_eq!(
            (c.flag("--board-gate"), c.flag("--asks")),
            (Some(""), Some("/a"))
        );
        assert!(c.only(&["--asks", "--ask-bin", "--board-gate"]).is_ok());
        assert!(
            c.only(&["--asks"]).is_err(),
            "a flag the op does not read is refused"
        );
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
