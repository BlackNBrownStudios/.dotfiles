//! Whether a run on a fleet worker or this machine still lives (plan P279): the worker itself (lost),
//! what ended the run with its machine (down: no answer, a reboot, an OOM kill), its tmux session, and
//! the replays headless runs leave open. One reap asks each worker once: the answer (`1` lost, else `0` and the boot time
//! the worker gave) is kept in the shell's REAP_HOST and handed back as `--answer`.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! host-lost HOST                             the answer for one worker, its miss streak in DIR/host-miss (settle.sh host_lost)
//! host-down --answer A HOST SLUG STARTED     how the item's run went with its machine (this one: A empty, a reboot or an OOM kill), `cause<TAB>said<TAB>was`; exit 1 for a run that did not (settle.sh host_down)
//! host-live-mark --answer A SLUG [STARTED SIDS]  a reap read the run live: touch DIR/host-live/SLUG; on a worker, once it gave its boot time; on this machine (STARTED SIDS), once claude_seen (settle.sh host_live_mark)
//! session-live SESSION SERVER [HOST]         exit 1 only on evidence the tmux session is gone (core.sh session_live)
//! replay-mark SERVER SESSION [HOST]          the slug a headless run's replay tagged its session with (settle.sh)
//! reap-replays                               close each headless run's replay once its item has left the run (settle.sh)
//!
//! `fleet-dispatch run-oomed <slug> <since>`: a sandboxed run's pane asks it before its tail (gateway.rs):
//! exit 0 when an OOM kill ended the run on this machine since then, so nothing judges it here.

use super::op::{text_out, verdict, Ops};
use super::{key_text, sys};
use crate::ask::sys::{run, Opt, Ran};
use crate::call::{need, say};
use crate::clock;
use crate::dispatch_constants::DISPATCH_HOST_DEAD as DEAD;
use crate::ere::Ere;
use crate::hosts;
use crate::json::Value;
use agent_core::cmd::unit_part;
use agent_core::files::touch;
use agent_core::live;
use agent_core::tmux::has_session;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const NO_ANSWER: i32 = 255; // mechanism: the exit fleet_host_run gives for a worker that did not answer
const LOST: &str = "1"; // mechanism: the answer of a worker that is lost
const OFF_ROSTER: &str = "is not in "; // mechanism: what fleet_host_run says of a worker off the roster

pub(crate) const OPS: &Ops = &[
    ("host-lost", &[], 1, |c| {
        Ok(text_out(&host_lost(c.word(0, "the worker")?)))
    }),
    ("host-down", &["--answer"], 3, |c| {
        let run = Run {
            host: c.word(0, "the worker")?,
            slug: c.word(1, "the item's slug")?,
            started: c.word(2, "the run's start")?,
        };
        let Some(down) = down(&run, need(c, "--answer")?) else {
            return Ok(1);
        };
        Ok(text_out(&down.why(run.host)))
    }),
    ("host-live-mark", &["--answer"], 3, |c| {
        let slug = c.word(0, "the item's slug")?;
        let here = match c.words.get(1) {
            None => None,
            Some(started) => Some((started.as_str(), c.word(2, "its sessions")?)),
        };
        live_mark(slug, need(c, "--answer")?, here);
        Ok(0)
    }),
    ("session-live", &[], 3, |c| {
        let at = Tmux {
            server: c.word(1, "the tmux server")?,
            session: c.word(0, "the tmux session")?,
            host: c.words.get(2).map_or("", String::as_str),
        };
        Ok(verdict(at.live()))
    }),
    ("replay-mark", &[], 3, |c| {
        let at = Tmux {
            server: c.word(0, "the tmux server")?,
            session: c.word(1, "the tmux session")?,
            host: c.words.get(2).map_or("", String::as_str),
        };
        Ok(text_out(&at.replay_of()))
    }),
    ("reap-replays", &[], 0, |_| {
        reap_replays(&sys::dir().join("replay"));
        Ok(0)
    }),
];

/// host_live_mark: a reap read the item's run live, on a worker whose host-lost answer is `answer`
/// (marked once it gave its boot time), or on this machine, `here` its start and session ids (marked
/// once claude_seen): touch DIR/host-live/SLUG.
pub(super) fn live_mark(slug: &str, answer: &str, here: Option<(&str, &str)>) {
    let file = state_file("host-live", slug);
    let seen = match here {
        None => btime(answer).is_some(),
        Some((started, sids)) => claude_seen(started, sids, mtime(&file)),
    };
    if seen {
        touch(&file);
    }
}

/// host_claude_live: whether a Claude process for one of `ids` runs on that fleet worker, its exit: 0
/// one does, 1 the worker answers and none does, any other when it cannot tell (255 ssh, 124 past the
/// `secs` bound, 2 a registry agent-core cannot list, 3 a worker with no /proc (macOS), where `agent-core
/// live alive` would read every Claude as gone, 127 a worker whose fleet build lacks agent-core, 64 one
/// whose agent-core predates the live verbs).
pub(super) fn host_claude_live(host: &str, ids: &[&str], secs: &str) -> i32 {
    let probe = "[ -r /proc/self/stat ] || exit 3; exec agent-core live alive \"$@\"";
    let mut words = vec!["timeout", secs, "bash", "-c", probe, "host-claude-live"];
    words.extend(ids);
    on_host(host, &words, &Opt::quiet()).code
}

/// `words` on that fleet worker over the one ssh path, or here when `host` is empty.
pub(super) fn on_host(host: &str, words: &[&str], o: &Opt) -> Ran {
    if host.is_empty() {
        return run(words, o);
    }
    let host_run = hosts::host_run();
    let mut argv = vec![host_run.as_str(), host];
    argv.extend(words);
    run(&argv, o)
}

fn whole(s: &str) -> Option<i64> {
    s.parse().ok()
}

/// `<dispatch dir>/<kind>/<name>`, its directory made. One that cannot be made is a mark not written,
/// as the bash's was, and the next reap writes it.
fn state_file(kind: &str, name: &str) -> PathBuf {
    let dir = sys::dir().join(kind);
    let _ = std::fs::create_dir_all(&dir);
    dir.join(name)
}

/// The file's mtime, 0 for none.
fn mtime(p: &Path) -> i64 {
    std::fs::metadata(p).map_or(0, |m| m.mtime())
}

/// What one more reap with no answer makes of a worker's miss streak (its file: the first miss's
/// epoch, touched at each later one).
#[derive(Debug, PartialEq)]
enum Miss {
    /// The first, or one so long after the last that the streak starts again.
    First,
    Again,
    /// The streak spans DISPATCH_HOST_DEAD: a peer's word decides.
    PastDead,
}

fn miss(first: Option<i64>, last: i64, now: i64, dead: i64) -> Miss {
    match first {
        Some(_) if now - last > dead => Miss::First,
        Some(first) if now - first >= dead => Miss::PastDead,
        Some(_) => Miss::Again,
        None => Miss::First,
    }
}

/// The answer for one worker. Only a streak of misses DISPATCH_HOST_DEAD long that a peer confirms is
/// lost: an item started twice costs more than one that waits.
pub(super) fn host_lost(host: &str) -> String {
    let r = on_host(
        host,
        &["awk", "/^btime / {print $2}", "/proc/stat"],
        &Opt::quiet(),
    );
    let answer = format!("0 {}", r.out.trim_end()).trim_end().to_string();
    let file = state_file("host-miss", host);
    if r.code != NO_ANSWER {
        let _ = std::fs::remove_file(&file);
        return answer;
    }
    // No witness of our own link: with the store 30 minutes from origin, this machine may be the one cut
    // off (2026-09-08: 21h of link loss), and one miss past DISPATCH_HOST_DEAD starts the run again.
    if !run(&["store-sync-age", "--origin"], &Opt::silent()).ok() {
        sys::logline(&format!("reap: fleet worker {host} did not answer, and this machine has not synced the store in 30 minutes either: no miss counted"));
        return answer;
    }
    let first = std::fs::read_to_string(&file).unwrap_or_default();
    let now = clock::now();
    let streak = miss(whole(first.trim()), mtime(&file), now, DEAD);
    match streak {
        Miss::First => {
            let _ = std::fs::write(&file, format!("{now}\n"));
            sys::logline(&format!("reap: fleet worker {host} did not answer; a reap {DEAD}s or more from now re-queues its items if it still has not"));
        }
        Miss::Again | Miss::PastDead => {
            touch(&file);
        }
    }
    let lost = streak == Miss::PastDead && peer_lost(host);
    if lost {
        LOST.into()
    } else {
        answer
    }
}

/// What a second lease home said of a worker this machine cannot reach.
#[derive(Debug, PartialEq)]
enum Peer {
    Unreached,
    Reached,
    /// It did not answer, has no fleet-host-run, lacks the worker on its roster, or missed it by a fault
    /// of its own (it does not resolve the worker's house-only name either).
    NoWitness,
}

/// Read the peer's `reach <exit>` line, its ssh's stderr before it.
fn peer_says(host: &str, out: &str, group: &str) -> Peer {
    let out = out.trim_end_matches('\n');
    let last = out.rsplit('\n').next().unwrap_or("");
    match last.strip_prefix("reach ").and_then(whole) {
        Some(255) => {
            let own_fault = hosts::ssh_why(host, out, group, hosts::agent_state).1;
            if own_fault || out.contains(OFF_ROSTER) {
                Peer::NoWitness
            } else {
                Peer::Unreached
            }
        }
        None | Some(126 | 127) => Peer::NoWitness,
        Some(_) => Peer::Reached,
    }
}

/// Whether a second lease home cannot reach the worker either; the first that can tell decides. One
/// that reaches it means the fault is this machine's own link: ctl-hel1 holding the lease could not
/// resolve the workstation's .lan name, and its reap would have run every live item there twice
/// (2026-12-17, ar-10186). With no witness nothing is re-queued.
fn peer_lost(host: &str) -> bool {
    let me = hosts::this_host();
    let homes = sys::read(&[&hosts::lease_tool(), "homes"], None).out;
    let group = hosts::Cfg::from_env().group;
    // The peer's shell expands $1; its ssh's stderr comes back for ssh_why.
    let ask = r#"fleet-host-run "$1" true 2>&1 >/dev/null; echo "reach $?""#;
    for p in homes.split_whitespace().filter(|p| *p != me && *p != host) {
        let r = on_host(p, &["bash", "-c", ask, "peer-reach", host], &Opt::quiet());
        match peer_says(host, &r.out, &group) {
            Peer::NoWitness => {}
            Peer::Unreached => {
                sys::logline(&format!(
                    "reap: fleet worker {host} does not answer {p} either"
                ));
                return true;
            }
            Peer::Reached => {
                sys::logline(&format!("reap: fleet worker {host} has not answered here for {DEAD}s but answers {p}, so this machine's link to it is the fault (fleet-node ready names it): its items stay"));
                return false;
            }
        }
    }
    sys::logline(&format!("reap: fleet worker {host} has not answered for {DEAD}s, and no other lease home answered to confirm it is down: its items stay"));
    false
}

/// The boot time in an answer; none for a worker that is lost or gave none (macOS has no /proc).
fn btime(answer: &str) -> Option<i64> {
    answer.strip_prefix("0 ").and_then(whole)
}

/// This machine's boot time. Its answer is never asked (host_lost): it is no worker to lose.
fn here_btime() -> Option<i64> {
    let stat = crate::var("DISPATCH_PROC_STAT");
    let stat = if stat.is_empty() { "/proc/stat" } else { &stat };
    stat_btime(&std::fs::read_to_string(stat).ok()?)
}

/// Whether a run here that this machine's boot would read as lost (booted_since) has a live Claude: its
/// process, never its tmux session, whose name comes back after a reboot without it. A registry that
/// will not read is live, as core.sh claude_pid_live has it.
fn claude_seen(started: &str, sids: &str, seen: i64) -> bool {
    let sids: Vec<&str> = sids.split_whitespace().collect();
    here_btime()
        .zip(clock::epoch_of(started))
        .is_some_and(|(boot, at)| booted_since(boot, at, seen))
        && live::rows().map_or(true, |rows| live::alive(&rows, &sids))
}

fn stat_btime(stat: &str) -> Option<i64> {
    stat.lines()
        .find_map(|l| l.strip_prefix("btime "))
        .and_then(|b| whole(b.trim()))
}

/// An item's run on its machine.
struct Run<'a> {
    host: &'a str,
    slug: &'a str,
    started: &'a str,
}

/// How a run went with its machine.
#[derive(Debug, PartialEq)]
enum Down {
    Lost,
    /// It booted at this epoch.
    Rebooted(i64),
    Oom,
}

impl Down {
    /// How settle_item says it: the reap event's cause, the console's words and the note's.
    fn why(&self, h: &str) -> String {
        match self {
            Down::Lost => format!("host {h} lost\tits host {h} is lost\tlost with its host {h}, unanswered for {DEAD}s"),
            Down::Rebooted(at) => format!("host {h} lost to a reboot\tits host {h} is lost to a reboot\tlost with its host {h}, which booted at {} after the run started", clock::utc_z(*at)),
            Down::Oom => format!("oom-killed on {h}\toom-killed on {h}\toom-killed on {h}: an OOM kill ended its agent scope"),
        }
    }
}

fn down(run: &Run, answer: &str) -> Option<Down> {
    if answer == LOST {
        return Some(Down::Lost);
    }
    // A start that is empty or does not parse is no witness of either.
    let started = clock::epoch_of(run.started)?;
    let seen = mtime(&sys::dir().join("host-live").join(run.slug));
    let boot = if run.host == hosts::this_host() {
        here_btime()
    } else {
        btime(answer)
    };
    if let Some(boot) = boot.filter(|b| booted_since(*b, started, seen)) {
        return Some(Down::Rebooted(boot));
    }
    oom_killed(run, started).then_some(Down::Oom)
}

/// Whether the machine booted after the run started and no reap has read the run live since: it answers
/// again and reads its sessions as gone, as runs that ended would (hp-victus, 2026-12-10: about 11
/// items closed failed stopped, ar-8935). `seen`, the live mark, keeps a run a restore reopened after
/// the boot, whose `started:` is the old one.
fn booted_since(boot: i64, started: i64, seen: i64) -> bool {
    started < boot && seen < boot
}

/// Whether an OOM kill ended the item's run on its machine since it started: the run did nothing wrong
/// (ar-9026). claude-acct names its scope agent-<project>-<item>-<pid>.scope. Two journals, one trip: the
/// scope's own, and the kernel log, which takes wheel or adm to read.
fn oom_killed(run: &Run, started: i64) -> bool {
    let unit = unit_part(run.slug);
    if unit.is_empty() {
        return false;
    }
    let (scope, since) = (format!("agent-*-{unit}-*.scope"), format!("@{started}"));
    let ask = r#"journalctl --user -u "$1" --since "$2" -q -o cat --no-pager; journalctl _TRANSPORT=kernel --since "$2" -q -o cat --no-pager -g "^oom-kill:""#;
    let words = ["bash", "-c", ask, "oom", &scope, &since];
    oom_line(&on_host(run.host, &words, &Opt::quiet()).out, &unit)
}

/// systemd-oomd killed the item's scope whole, all a killed tmux pane scope logs (ar-9368), or the kernel
/// killed the run's own process in it, which only the kernel log names. A scope is OOMPolicy=continue
/// (acct/launch.rs), so a kill of a child (hp-victus's rustc) leaves the run going and is no witness,
/// though the unit logs one line for both (ar-11284). opencode's npm package names its binary opencode.exe
/// on Linux too; the leading dot is allowed for a wrapper that renames it. codex is a native binary named
/// codex in both installs, the Arch package and npm's platform package, whose node launcher spawns it.
fn oom_line(journal: &str, unit: &str) -> bool {
    let unit = unit.replace('\\', r"\\");
    Ere::new(&format!(r"systemd-oomd killed [1-9][0-9]* process|task_memcg=[^,]*/agent-[^/,]*-{unit}-[0-9]+\.scope,task=(claude|codex|\.?opencode(\.exe)?|agy),"))
        .is_match(journal)
}

/// `run-oomed <slug> <since>`: exit 0, said, when an OOM kill ended the item's run here since then.
pub fn run_oomed_verb(args: &[String]) -> i32 {
    let [slug, since] = args else {
        say(sys::TOOL, "run-oomed: needs a slug and a time");
        return 2;
    };
    let run = Run {
        host: "",
        slug,
        started: since,
    };
    let killed = clock::epoch_of(since).is_some_and(|at| oom_killed(&run, at));
    if killed {
        say(sys::TOOL, &format!("run-oomed: an OOM kill ended {slug}'s run, so nothing judges it here: reap requeues it"));
    }
    i32::from(!killed)
}

/// A tmux session on a server, here or on a fleet worker (`host`, empty for here).
pub(super) struct Tmux<'a> {
    pub server: &'a str,
    pub session: &'a str,
    pub host: &'a str,
}

impl Tmux<'_> {
    /// False only on evidence: tmux says the session is gone, or its worker left the roster, so nothing
    /// could ever answer for it. A worker that does not answer cannot tell, and cannot-tell is live.
    pub(super) fn live(&self) -> bool {
        if self.host.is_empty() || self.host == hosts::this_host() {
            return has_session(self.server, self.session, crate::status);
        }
        let target = format!("={}", self.session);
        let words = ["tmux", "-L", self.server, "has-session", "-t", &target];
        let kept = Opt {
            capture_err: true,
            ..Opt::default()
        };
        !gone(&on_host(self.host, &words, &kept))
    }

    /// The slug a headless run's replay tagged the session with (@headless, gateway.rs): empty
    /// while the run is going, or the session is gone.
    fn replay_of(&self) -> String {
        let target = format!("={}:", self.session);
        let words = ["tmux", "-L", self.server, "show-options", "-qv", "-t"];
        let words = [&words[..], &[&target, "@headless"]].concat();
        let r = on_host(self.host, &words, &Opt::quiet());
        r.out.trim_end_matches('\n').to_string()
    }

    fn close(&self) -> bool {
        let words = ["tmux-close", "-L", self.server, "session", self.session];
        on_host(self.host, &words, &Opt::silent()).ok()
    }
}

/// Whether the tmux session is alive (core.sh session_live): false only on evidence it is gone.
pub(super) fn session_live(server: &str, session: &str, host: &str) -> bool {
    Tmux {
        server,
        session,
        host,
    }
    .live()
}

/// What a worker's `has-session` says of a session: gone on tmux's own 1, or off the roster.
fn gone(r: &Ran) -> bool {
    r.code == 1 || (r.code == NO_ANSWER && r.err.contains(OFF_ROSTER))
}

/// Close each headless run's replay once its item has left the run. The start records the session as
/// `replay/<slug>@<session>` (server, session, host), one per run of the slug, since a move to queued/
/// drops the item's own `session:`.
fn reap_replays(dir: &Path) {
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = all.flatten().map(|e| e.path()).collect();
    files.sort();
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        if !name.starts_with('.') && replay_over(&name, &text) {
            let _ = std::fs::remove_file(&f);
        }
    }
}

/// Whether a replay's record is spent: it names no session, the replay was closed here, or its session
/// is gone. Only a session whose @headless names the item is closed, so a run is never cut short.
fn replay_over(name: &str, text: &str) -> bool {
    let slug = name.rsplit_once('@').map_or(name, |(slug, _)| slug);
    let Some(at) = replay_record(text) else {
        return true;
    };
    // An item is never deleted (done/ keeps it), so no answer is a queue that could not be read: keep it.
    let Some(it) = sys::show(slug) else {
        return false;
    };
    if on_replay(&it, &at) {
        return false;
    }
    if at.replay_of() != slug {
        return !at.live();
    }
    let closed = at.close();
    if closed {
        let (sess, state) = (at.session, key_text(&it, "state"));
        sys::logline(&format!(
            "closed {sess}: the headless run of queue item {slug} left its run ({state})"
        ));
    }
    closed
}

fn replay_record(text: &str) -> Option<Tmux<'_>> {
    let mut cells = text.lines().next()?.split('\t');
    let (server, session) = (cells.next()?, cells.next()?);
    let host = cells.next().unwrap_or("");
    (!server.is_empty() && !session.is_empty()).then_some(Tmux {
        server,
        session,
        host,
    })
}

/// An item running or in review on the replay's session keeps it: reap_once reads a review one on a PR
/// as ended, so own_parked_pr gives the PR an owner.
fn on_replay(it: &Value, at: &Tmux) -> bool {
    let state = key_text(it, "state");
    state != "done"
        && state != "queued"
        && it.at("session").as_str() == Some(&format!("{}:{}", at.server, at.session))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::test_util::{write, Scratch};

    #[test]
    fn a_miss_streak_is_dead_only_unbroken_and_a_dead_window_long() {
        assert_eq!(miss(None, 0, 1000, 600), Miss::First);
        assert_eq!(miss(Some(1000), 1000, 1300, 600), Miss::Again);
        assert_eq!(miss(Some(1000), 1300, 1600, 600), Miss::PastDead);
        // NEGATIVE CONTROL: the last miss is over a window old, so the streak broke and starts again
        assert_eq!(miss(Some(1000), 1300, 1901, 600), Miss::First);
    }

    #[test]
    fn a_peer_is_a_witness_only_when_its_own_side_works() {
        let says = |out: &str| peer_says("hp-victus", out, "fleet_workers");
        let timed_out = "ssh: connect to host x port 22: Connection timed out\nreach 255\n";
        assert_eq!(says(timed_out), Peer::Unreached);
        assert_eq!(says("reach 0\n"), Peer::Reached);
        assert_eq!(says("reach 1"), Peer::Reached);
        // NEGATIVE CONTROL: no answer, no fleet-host-run there, its own resolver or roster at fault
        let unresolved =
            "ssh: Could not resolve hostname hp.lan: Name or service not known\nreach 255";
        let off = "fleet-hosts: hp-victus is not in fleet_workers\nreach 255";
        for out in ["", "noise", "reach 127", "reach 126", unresolved, off] {
            assert_eq!(says(out), Peer::NoWitness, "{out}");
        }
    }

    #[test]
    fn a_run_is_lost_to_a_reboot_only_when_it_predates_the_boot_and_was_not_seen_since() {
        assert!(booted_since(2000, 1000, 0) && booted_since(2000, 1000, 1999));
        // NEGATIVE CONTROL: started after the boot, or read live after it
        assert!(!booted_since(2000, 2000, 0) && !booted_since(2000, 1000, 2000));
        assert_eq!(
            (btime("0 1761000000"), btime("0"), btime("1"), btime("")),
            (Some(1_761_000_000), None, None, None)
        );
        assert_eq!(
            stat_btime("cpu  1 2\nbtime 1761000000\nprocesses 9\n"),
            Some(1_761_000_000)
        );
        assert_eq!(stat_btime("cpu  1 2\n"), None);
    }

    #[test]
    fn a_lost_worker_needs_no_start_and_an_unreadable_start_is_no_witness() {
        let run = |started| Run {
            host: "w",
            slug: "fix-x",
            started,
        };
        assert_eq!(down(&run(""), "1"), Some(Down::Lost));
        // NEGATIVE CONTROL: a worker that answered, its boot after no start this can read
        assert_eq!(down(&run(""), "0 2000"), None);
        assert_eq!(down(&run("soon"), "0 2000"), None);
    }

    #[test]
    fn each_way_down_says_its_cause_its_words_and_its_note() {
        assert_eq!(
            Down::Lost.why("w"),
            "host w lost\tits host w is lost\tlost with its host w, unanswered for 1800s"
        );
        assert_eq!(Down::Rebooted(0).why("w"), "host w lost to a reboot\tits host w is lost to a reboot\tlost with its host w, which booted at 1970-01-01T00:00:00Z after the run started");
        assert_eq!(
            Down::Oom.why("w"),
            "oom-killed on w\toom-killed on w\toom-killed on w: an OOM kill ended its agent scope"
        );
    }

    #[test]
    fn an_oom_kill_of_the_scope_or_of_the_runs_own_process_is_a_witness() {
        let unit = r"fix\x2dcrash";
        let killed = |journal: &str| oom_line(journal, unit);
        let kernel = |item: &str, task: &str| {
            let scope = format!("agent-game-{item}-4242.scope");
            format!("noise\noom-kill:constraint=CONSTRAINT_MEMCG,cpuset={scope},task_memcg=/user.slice/app.slice/{scope},task={task},pid=7,uid=1000\n")
        };
        assert!(killed(
            "Started x\nsystemd-oomd killed 12 process(es) in this unit.\nConsumed 1s"
        ));
        for task in [
            "claude",
            "codex",
            "opencode",
            "opencode.exe",
            ".opencode",
            "agy",
        ] {
            assert!(killed(&kernel(unit, task)), "{task}");
        }
        // NEGATIVE CONTROL: a child alone (codex-code-mode is codex's helper, its comm cut to 15), another
        // item, a longer slug's tail, the line the unit logs for either, and an oomd line that killed nothing
        for journal in [
            kernel(unit, "rustc"),
            kernel(unit, "codex-code-mode"),
            kernel(r"fix\x2dother", "claude"),
            kernel(r"fix\x2dcrash\x2dtwo", "claude"),
            "The kernel OOM killer killed some processes in this unit.".into(),
            "Failed with result 'oom-kill'.".into(),
            "systemd-oomd killed 0 process(es)".into(),
            String::new(),
        ] {
            assert!(!killed(&journal), "{journal}");
        }
    }

    #[test]
    fn a_session_is_gone_only_on_tmuxs_word_or_a_worker_off_the_roster() {
        let ran = |code, err: &str| Ran {
            code,
            out: String::new(),
            err: err.into(),
        };
        assert!(gone(&ran(1, "")));
        assert!(gone(&ran(255, "fleet-hosts: w is not in fleet_workers\n")));
        // NEGATIVE CONTROL: live, no answer, and a tool that did not run
        for r in [ran(0, ""), ran(255, "Connection timed out"), ran(127, "")] {
            assert!(!gone(&r));
        }
    }

    #[test]
    fn a_replays_record_names_its_session_and_the_item_on_it_keeps_it() {
        let at = replay_record("lab\tgame-1\trazer\n").unwrap();
        assert_eq!((at.server, at.session, at.host), ("lab", "game-1", "razer"));
        let at = replay_record("lab\tgame-1\t\n").unwrap();
        assert_eq!(at.host, "");
        assert!(replay_record("").is_none() && replay_record("lab\t\t\n").is_none());
        let on = |it: &str| on_replay(&json::parse(it).unwrap(), &at);
        assert!(on(r#"{"state":"review","session":"lab:game-1"}"#));
        // NEGATIVE CONTROL: left the run, or on another session
        assert!(!on(r#"{"state":"done","session":"lab:game-1"}"#));
        assert!(
            !on(r#"{"state":"queued"}"#) && !on(r#"{"state":"running","session":"lab:game-2"}"#)
        );
    }

    #[test]
    fn a_record_that_names_no_session_is_dropped_and_a_dotfile_is_not_read() {
        let s = Scratch::new("hostlive-replays");
        write(&s.0.join("a@b"), "");
        write(&s.0.join(".tmp"), "");
        reap_replays(&s.0);
        assert!(!s.0.join("a@b").exists() && s.0.join(".tmp").exists());
        reap_replays(&s.0.join("none"));
    }
}
