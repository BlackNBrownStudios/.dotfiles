//! One store-sync run: what differs between the two stores, the run's state, and the small reads every step
//! shares (git in the store, the log, a page).

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::Ctx;
use crate::store_remote as remote;
use agent_core::forge::remote::git_cmd;

/// The die code, outside a sync's own 1 and 3.
pub(super) const EX_DIE: i32 = 2; // mechanism: store-sync's die code, the exit its callers read
/// A sync that could not commit exits this, outside the unit's SuccessExitStatus=1, so the unit
/// fails: on 2026-11-18 a stale index.lock failed every ~/.agent commit for two hours as clean runs.
pub(super) const EXIT_NO_COMMIT: i32 = 3; // mechanism: the exit code the unit reads as a failure
/// The one branch either store syncs.
pub(super) const BRANCH: &str = "master";
/// How long backup may go without taking HEAD while origin answers, before the page: an hour of a
/// dead backup rather than one bad Wi-Fi moment. Time, not a run count: write hooks run many syncs.
const BACKUP_ALERT_AFTER_S: i64 = 3600; // mechanism: the page's grace, the bash's own
/// A sync waits this long for another one on this machine to finish; past it the write stays
/// committed or on disk, and the next sync pushes it.
const LOCK_WAIT_S: u64 = 300; // mechanism: a bound on one sync's wait behind another; STORE_SYNC_LOCK_WAIT_S lets a test shorten it

/// What a plain sync leaves to the timer's bulk pass: the paths agent.attributes tags `store-sync=bulk` (ar-12658).
const BULK_EXCLUDE: &str = ":(exclude,attr:store-sync=bulk)"; // mechanism: a git pathspec, the attribute agent.attributes sets

/// What a write hook (--now) commits in the agent store: the coordination state (intake: the per-host ledger
/// `notes log` reads; quarantine: Sentinel's, taken on any machine; holds: agent-hold's, whose release waited on
/// a starved bulk pass for an hour on 2026-12-08, ar-8390; watch-requests: a peer's Sentinel verb and the
/// holder's answer, which a caller waits on, ar-8938; plans: a close ticks its plan's box, and a close that
/// reached a peer minutes before its tick tripped queue-plan-drift there, ar-10505), never the bulk logs.
const AGENT_NOW: [&str; 9] = [
    "queue",
    "asks",
    "presence",
    "lease-ready",
    "intake",
    "quarantine",
    "holds",
    "watch-requests",
    "plans",
];

/// notes-cli's write locks over vault files, which a merge holds (turn's write_lock): `.outbox.lock` and
/// `.captures.lock` beside the default outbox.md and captures/ (outbox.rs, inbox.rs; true: in the vault),
/// the rest in its state dir (config.rs, ~/.local/state/notes). Its ingest.lock guards a file outside the
/// vault. tests/unit/store_sync_board.bats fails when notes-cli names a lock this list lacks.
const NOTES_LOCKS: [(bool, &str); 7] = [
    (false, "ptask.lock"),
    (true, ".outbox.lock"),
    (true, ".captures.lock"),
    (false, "backlog.lock"),
    (false, "report.lock"),
    (false, "phone.lock"),
    (false, "improvements.lock"),
];

/// A run's end: its exit code.
#[derive(Debug, PartialEq)]
pub(super) struct Exit(pub i32);

pub(super) type R<T = ()> = Result<T, Exit>;

/// The engine's die: why on stderr under its name, and exit 2.
pub(super) fn die(msg: &str) -> Exit {
    eprintln!("store-sync: {msg}");
    Exit(EX_DIE)
}

/// A store's clone, its sync dir, its conf, its ssh key, its `--now` paths and its write locks.
type Layout = (
    PathBuf,
    PathBuf,
    Option<PathBuf>,
    String,
    Vec<String>,
    Vec<PathBuf>,
);

/// Where the store `name` lives on this machine.
fn layout(name: &str, home: &Path) -> R<Layout> {
    let key = |k: &str| {
        fleet_base::env_set("STORE_SYNC_SSH_KEY")
            .unwrap_or_else(|| home.join(".ssh").join(k).to_string_lossy().into_owned())
    };
    match name {
        "agent" => {
            let s = agent_core::store::root();
            let conf = fleet_base::env_set("STORE_SYNC_CONF")
                .map_or_else(|| home.join(".config/agentctl/store.env"), PathBuf::from);
            let now = AGENT_NOW.iter().map(|p| p.to_string()).collect();
            let sd = s.join(".sync");
            Ok((s, sd, Some(conf), key("id_agent_sync"), now, vec![]))
        }
        "notes" => {
            let s =
                fleet_base::env_set("NOTES_DIR").map_or_else(|| home.join(".notes"), PathBuf::from);
            let state = home.join(".local/state/notes");
            let locks = NOTES_LOCKS
                .iter()
                .map(|(vault, f)| if *vault { s.join(f) } else { state.join(f) })
                .collect();
            let sd = home.join(".local/state/notes-sync");
            Ok((s, sd, None, key("id_notes_sync"), vec![".".into()], locks))
        }
        n => Err(die(&format!("unknown store '{n}' (agent or notes)"))),
    }
}

/// One run's state.
#[derive(Default)]
pub(super) struct Run {
    pub ctx: Ctx,
    /// The agent store's env file of remote URLs; the notes clone keeps its own remotes.
    pub conf: Option<PathBuf>,
    pub key: String,
    /// A clone pushes only once `store-sync join` made it a peer of the shared store (the agent store).
    pub needs_join: bool,
    pub now_paths: Vec<String>,
    pub write_locks: Vec<PathBuf>,
    pub lock_wait: u64,
    /// `all` (a plain sync, every path but the bulk ones), `bulk` (the timer's, every path), `now` (a write hook's) or
    /// `fresh` (a read's, the `now` paths).
    pub mode: &'static str,
    /// A background sync: it waits out the host's pace first (`pace`).
    pub paced: bool,
    pub paths: Vec<String>,
    /// Leave backup to the timer's bulk pass (`--no-backup`, the whole-store fresh).
    pub no_backup: bool,
    pub primary: String,
    pub backup: String,
    pub sync_lock: Option<File>,
    pub held: Vec<File>,
    pub due: Option<bool>,
    /// The snapshot tree of a HEAD tree: (of, tree, the files it leaves out).
    pub snap: Option<(String, String, String)>,
    pub down: HashSet<String>,
    pub why: HashMap<String, String>,
    pub merge_err: String,
    /// How this run's last merge of each remote ended: why it was refused, or none (track_refused).
    pub merges: HashMap<String, Option<String>>,
    pub conflict_files: String,
    pub push_err: String,
    pub fetch_err: String,
    pub push_race: bool,
}

impl Run {
    /// A run of the store `name`.
    pub fn new(name: &str) -> R<Run> {
        let home = PathBuf::from(fleet_base::var("HOME"));
        let (store, sync_dir, conf, key, now_paths, write_locks) = layout(name, &home)?;
        let ctx = Ctx {
            store,
            sync_dir,
            host: fleet_store::hosts::short_name(),
            name: name.into(),
        };
        Ok(Run {
            ctx,
            conf,
            key,
            needs_join: name == "agent",
            now_paths,
            write_locks,
            lock_wait: crate::env_i64("STORE_SYNC_LOCK_WAIT_S", LOCK_WAIT_S as i64).max(0) as u64,
            mode: "all",
            paths: vec![".".into(), BULK_EXCLUDE.into()],
            ..Run::default()
        })
    }

    pub fn store(&self) -> String {
        self.ctx.store.to_string_lossy().into_owned()
    }

    pub fn sync_file(&self, name: &str) -> PathBuf {
        self.ctx.sync_dir.join(name)
    }

    /// The marker `store-sync join` writes when this clone is a peer of the shared store.
    pub fn peer_file(&self) -> PathBuf {
        self.sync_file("peer")
    }

    /// A line in sync.log, and on stdout unless the run is quiet.
    pub fn log(&self, msg: &str) {
        self.ctx.log(false, msg);
        if !super::quiet() {
            println!("{msg}");
        }
    }

    /// A git in the store whose auto maintenance expires no reflog (remote::NO_DETACHED_EXPIRE).
    pub fn g(&self) -> Command {
        let mut c = git_cmd(&self.ctx.store, &remote::NO_DETACHED_EXPIRE);
        c.stdin(Stdio::null());
        c
    }

    /// A git in the store exits 0, its output dropped.
    pub fn ok(&self, args: &[&str]) -> bool {
        let mut c = self.g();
        c.args(args).stdout(Stdio::null()).stderr(Stdio::null());
        fleet_base::succeeds(&mut c)
    }

    /// A git's stdout less its trailing newlines, when it exits 0.
    pub fn out(&self, args: &[&str]) -> Option<String> {
        let mut c = self.g();
        c.args(args);
        fleet_base::stdout_of(&mut c)
    }

    /// `rev-parse -q --verify <spec>`, empty when it names nothing.
    pub fn rev(&self, spec: &str) -> String {
        self.out(&["rev-parse", "-q", "--verify", spec])
            .unwrap_or_default()
    }

    pub fn short_head(&self) -> String {
        self.out(&["rev-parse", "--short", "HEAD"])
            .unwrap_or_default()
    }

    pub fn ancestor(&self, a: &str, b: &str) -> bool {
        self.ok(&["merge-base", "--is-ancestor", a, b])
    }

    pub fn has_remote(&self, r: &str) -> bool {
        self.ok(&["remote", "get-url", r])
    }

    /// refs/remotes/<r>/master, empty before the first fetch.
    pub fn ref_of(&self, r: &str) -> String {
        self.rev(&format!("refs/remotes/{r}/{BRANCH}"))
    }

    /// A git that talks to `r` from the store: exit 0, and its stdout and stderr.
    pub fn net(&self, r: &str, args: &[&str]) -> (bool, String) {
        let mut c = remote::net(r, &self.key, true);
        c.arg("-C").arg(&self.ctx.store).args(args);
        both(&mut c)
    }

    /// A page to the human on a change of state, never on every run; a sync never fails on it. Under systemd the
    /// login PATH is absent, hence the fallback.
    pub fn notify(&self, prio: &str, msg: &str) {
        let home = Path::new(&fleet_base::var("HOME")).join(".local/bin/agent-notify");
        let n = fleet_base::which("agent-notify").unwrap_or(home);
        if !agent_core::paths::executable(&n) {
            return;
        }
        let mut c = Command::new(n);
        c.args([
            "-t",
            &format!("store-sync {}", self.ctx.name),
            "-p",
            prio,
            msg,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        let _ = fleet_base::status(&mut c);
    }

    /// backup-failures holds "<epoch of the first failed sync> [paged]" while origin answers and backup does not
    /// take HEAD; page once past BACKUP_ALERT_AFTER_S and once on recovery. A silently stale backup once went a
    /// month unseen (notes, from 2026-06-17).
    pub fn track_backup(&self, ok: bool) {
        let fails = self.sync_file("backup-failures");
        // lossy: an unread mark only starts the time to the page again, and the next write makes it readable.
        let text = std::fs::read_to_string(&fails).unwrap_or_default();
        let mut w = text.lines().next().unwrap_or("").split_whitespace();
        let (first, paged) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
        let name = &self.ctx.name;
        let host = &self.ctx.host;
        if ok {
            if !paged.is_empty() {
                self.notify(
                    "normal",
                    &format!("The {name} store's backup took HEAD again on {host}."),
                );
            }
            let _ = std::fs::remove_file(&fails);
            let _ = std::fs::remove_file(self.sync_file("backup-tried"));
            return;
        }
        let now = fleet_base::clock::now();
        let Some(first) = first
            .parse::<i64>()
            .ok()
            .filter(|_| first.bytes().all(|b| b.is_ascii_digit()))
        else {
            agent_core::files::report_write(&fails, std::fs::write(&fails, format!("{now}\n")));
            agent_core::files::touch(&self.sync_file("backup-tried"));
            return;
        };
        if !paged.is_empty() || now - first < BACKUP_ALERT_AFTER_S {
            return;
        }
        let log = self.sync_file("sync.log");
        self.notify("high", &format!("The {name} store's backup has not taken a write on {host} for {} minutes, so the off-site copy is going stale. See {}", (now - first) / 60, log.display()));
        agent_core::files::report_write(&fails, std::fs::write(&fails, format!("{first} paged\n")));
    }
}

/// A command's exit 0, and its stdout then stderr as text.
pub(super) fn both(c: &mut Command) -> (bool, String) {
    c.stdin(Stdio::null());
    match fleet_base::output(c) {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.success(), s)
        }
        Err(e) => (false, e.to_string()),
    }
}

/// The last line of a command's output, cut to 200 characters: why it failed, for a log line.
pub(super) fn last_line(s: &str) -> String {
    let s = s.trim_end_matches('\n');
    s.rsplit('\n')
        .next()
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// The time in a commit message: `2026-12-31_20:44:08`.
pub(super) fn stamp() -> String {
    let at = fleet_base::clock::local_is(fleet_base::clock::now());
    at.get(..19).unwrap_or(&at).replacen('T', "_", 1)
}

/// Mark every descriptor this process inherited past stdio close-on-exec, so no git or fork holds a caller's
/// lock: an inherited agent-queue fd 8 held every queue write behind a sync waiting on its own lock
/// (2026-11-18), and a detached auto gc holding the sync lock held every later sync (ar-10933). Files this
/// process opens are close-on-exec already.
pub(super) fn close_inherited() {
    unsafe extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    const F_SETFD: i32 = 2; // mechanism: the kernel's fcntl command number
    const FD_CLOEXEC: i32 = 1; // mechanism: the kernel's flag bit
    let Ok(dir) = std::fs::read_dir("/dev/fd") else {
        return;
    };
    let fds: Vec<i32> = dir
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd > 2)
        .collect();
    for fd in fds {
        // SAFETY: F_SETFD on an fd number only sets its flag; a number closed since the listing returns EBADF.
        unsafe {
            fcntl(fd, F_SETFD, FD_CLOEXEC);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_last_line_is_the_last_non_final_line_cut_to_200() {
        assert_eq!(last_line("a\nb\n"), "b");
        assert_eq!(last_line(""), "");
        assert_eq!(last_line(&"x".repeat(300)).len(), 200);
    }

    #[test]
    fn a_stamp_reads_as_date_and_time_joined_by_an_underscore() {
        let s = stamp();
        assert_eq!(s.len(), 19);
        assert_eq!(&s[10..11], "_");
    }
}
