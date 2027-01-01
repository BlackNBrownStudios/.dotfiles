//! `fleet-dispatch record [--here]` (plan P227): the pane record of every world a manifest declares on
//! this machine, then, on the fleet lease holder and unless `--here`, each fleet worker's: its
//! queue-item events (worker_records), the dotfiles pulls the done lines call for (pull_live) and its
//! own pane record (on_workers). fleet-state.service runs it each minute, so a record is at most that
//! old; a world's sockets give no event to await for a pane's cwd or id. That tick also wakes a paced
//! restore's next batch here (restore_tick) and takes the CPU sample the load pace reads (cpu_sample).
//!
//! restore (bash, until P235) reaches two of these through `fleet-dispatch store <op>`:
//! record-here                 this machine's pane records, under record's lock
//! on-workers -- VERB [ARG..]  `fleet-dispatch VERB --here ARG..` on every fleet worker

use super::load::{cpu_set, CPU_SPAN_MAX};
use super::op::Ops;
use super::sys::{logline, TOOL};
use crate::ask::sys::{run, Opt, Ran};
use agent_core::files::{replace, report_write};
use agent_core::paths;
use fleet_base::call::{say, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::hosts;
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// A start of dotfiles-autopull that fails on a host that answers is a fault to say, not a minute retry.
const PULL_TRIES: u32 = 3; // mechanism: tries before the pair is dropped, said with the command to run
/// A lost server this soon after a planned reboot's boot does not page.
const PLANNED_REBOOT_WINDOW_S: i64 = 1800; // mechanism: the boot window in which a lost server is the planned reboot's own
/// One worker's read; ssh answers or the next minute asks again.
const WORKER_RECORD_SECS: i64 = 20; // mechanism: bounds one read inside the minute tick, which the next tick repeats
/// The longest local end of each worker call of the fan-out; a tighter FLEET_SSH_DEADLINE wins. The
/// `timeout` inside a worker call runs on the worker, where a wedged one (hp-victus, sshd up and the
/// command never returned, 2026-12-10, ar-8759) never starts it.
const WORKER_CALL_SECS: i64 = 50; // mechanism: keeps one wedged worker inside the minute tick; env of this name

/// The variables every worker call of one fan-out gets.
type Env<'a> = [(&'a str, &'a str)];

pub(crate) const OPS: &Ops = &[
    ("record-here", &[], 0, record_here_op),
    ("on-workers", &[], usize::MAX, on_workers_op),
];

fn record_here_op(_: &Call) -> Result<i32, String> {
    Ok(i32::from(!record_here()))
}

/// `fleet-dispatch <verb> --here <rest>` on every fleet worker (restore.sh `on_workers`): one roster read.
pub(super) fn on_each_worker(verb: &str, rest: &[String]) -> i32 {
    let fleet = Fleet::read(verb);
    let env = [("FLEET_HOSTS_JSON", fleet.json.as_str())];
    on_workers(false, &fleet.names, verb, rest, &env)
}

fn on_workers_op(c: &Call) -> Result<i32, String> {
    let verb = c.word(0, "a verb")?;
    Ok(on_each_worker(verb, &c.words[1..]))
}

pub fn verb(args: &[String]) -> i32 {
    let here = args.first().is_some_and(|a| a == "--here");
    // On a worker too: its cpu-read (load.rs), which the dispatching machine's probe asks for, has
    // nothing to read against without it, and the pace falls back to the 1-min load average.
    cpu_sample();
    if !record_here() {
        return 1;
    }
    restore_tick();
    // The lease holder runs fleet-state.service, the one minute record, and no other machine fans
    // out, or each would ask every one.
    if here || run(&["fleet-lease", "held"], &Opt::silent()).code != 0 {
        return 0;
    }
    // One deadline and one wedged-host dir for every call (host_ssh.rs), so a worker that
    // ran past it on the first read is skipped on the second.
    let call = number("WORKER_CALL_SECS", WORKER_CALL_SECS);
    let deadline = number("FLEET_SSH_DEADLINE", call).min(call).to_string();
    let given = fleet_base::env_set("FLEET_SSH_WEDGED_DIR");
    let own = if given.is_none() { wedged_dir() } else { None };
    let fleet = Fleet::read("record");
    let mut env = vec![
        ("FLEET_HOSTS_JSON", fleet.json.as_str()),
        ("FLEET_SSH_DEADLINE", deadline.as_str()),
    ];
    if let Some(dir) = own.as_deref().or(given.as_deref()) {
        env.push(("FLEET_SSH_WEDGED_DIR", dir));
    }
    worker_records(&fleet.names, &env);
    let rc = on_workers(true, &fleet.names, "record", &[], &env);
    if let Some(dir) = own {
        let _ = fs::remove_dir_all(dir);
    }
    rc
}

/// A new private directory of this run's, as fleet_ssh_bound's `mktemp -d` makes one: a name another
/// user cannot guess, and never one already there. A run killed by a signal leaves it in TMPDIR.
pub(super) fn wedged_dir() -> Option<String> {
    let random = RandomState::new().build_hasher().finish();
    let dir = std::env::temp_dir().join(format!("fleet-ssh-wedged.{random:016x}"));
    fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
    Some(dir.display().to_string())
}

fn number(name: &str, default: i64) -> i64 {
    fleet_base::env_set(name)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn path_or_home(name: &str, rel: &str) -> PathBuf {
    paths::env_path(name).unwrap_or_else(|| agent_core::session::home().join(rel))
}

/// A file's text, empty when it does not read.
fn text(path: &Path) -> String {
    fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// One read of the roster for a whole fan-out: the workers, and the roster every `fleet-host-run`
/// is handed so none reads it again (fleet-hosts.sh fleet_hosts).
struct Fleet {
    names: Vec<String>,
    json: String,
}

impl Fleet {
    /// The caller's FLEET_HOSTS_JSON when it holds one, else the inventory; a roster that does not
    /// read is said under `verb`, and fans out to no one.
    fn read(verb: &str) -> Fleet {
        let read = std::env::var("FLEET_HOSTS_JSON").map_or_else(
            |_| hosts::rows(&hosts::Cfg::from_env()),
            |held| Ok(json::values(&held)),
        );
        let rows = read.unwrap_or_else(|e| {
            say(TOOL, &format!("{verb}: {e}"));
            Vec::new()
        });
        let lines: Vec<String> = rows.iter().map(Value::to_json).collect();
        Fleet {
            names: hosts::but(&rows, &hosts::this_host()),
            json: lines.join("\n"),
        }
    }
}

// --- this machine ------------------------------------------------------------------------------

/// The pane record of every world a manifest declares, under record's lock. false: no lock.
/// agent-panel lists every harness, and the record's `claude` field is a Claude conversation restore
/// reopens, so only harness claude rows are joined.
pub(super) fn record_here() -> bool {
    let panes = super::restore::panes_dir();
    let lock = fs::create_dir_all(&panes).and_then(|()| File::create(panes.join(".lock")));
    let Ok(lock) = lock.and_then(|f| f.lock().map(|()| f)) else {
        say(TOOL, "record: cannot lock the pane records");
        return false;
    };
    let listed = run(&["agent-panel", "list", "--json"], &Opt::quiet());
    let panel = if listed.code == 0 {
        // A list that does not parse keeps the last record.
        json::slurp(&listed.out, "agent-panel")
            .map_err(|e| say(TOOL, &format!("record: {e}; each record stays as it was")))
            .ok()
    } else {
        say(
            TOOL,
            "record: agent-panel failed; each record stays as it was",
        );
        None
    };
    let manifests = path_or_home("TMUX_SERVERS_DIR", ".config/tmux-servers");
    let mut servers: Vec<String> = fs::read_dir(manifests)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".conf").map(str::to_string))
        .filter(|n| !n.starts_with('.'))
        .collect();
    servers.sort();
    for server in &servers {
        record_world(&panes, server, panel.as_deref());
    }
    drop(lock);
    true
}

/// Rewrite a server's record, after noticing the server it described is gone. A server has an
/// instance (pid and start time), so one restarted between two records still shows.
fn record_world(panes: &Path, server: &str, panel: Option<&[Value]>) {
    let file = panes.join(format!("{server}.json"));
    let tmux = |rest: &[&str]| -> Ran {
        let mut argv = vec!["tmux", "-L", server];
        argv.extend(rest);
        run(&argv, &Opt::quiet())
    };
    let inst = tmux(&["display-message", "-p", "#{pid} #{start_time}"]).out;
    let inst = inst.trim_end_matches('\n');
    if recorded_instance(&text(&file)).is_some_and(|was| was != inst) {
        world_lost(panes, server);
    }
    let Some(panel) = panel.filter(|_| !inst.is_empty()) else {
        return;
    };
    // Tab, not \037: tmux 3.4 and 3.5a print a control byte in a -F format as octal text, and a tab raw.
    let listed = tmux(&[
        "list-panes",
        "-a",
        "-F",
        "#{pane_id}\t#{session_name}\t#{window_name}\t#{pane_current_path}",
    ]);
    if listed.code != 0 {
        return;
    }
    let at = clock::local_is(clock::now());
    let doc = world(server, inst, &at, &listed.out, panel);
    if let Err(e) = replace(&file, format!("{}\n", doc.to_pretty())) {
        say(TOOL, &format!("record: {}: {e}", file.display()));
    }
}

/// The server instance a record describes; none when it names none, so no server reads as lost.
fn recorded_instance(record: &str) -> Option<String> {
    let doc = json::parse(record.trim())?;
    let instance = doc.at("instance").as_str().filter(|w| !w.is_empty())?;
    Some(instance.to_string())
}

/// The record of `server`: tmux's pane lines joined to agent-panel's Claude rows.
fn world(server: &str, instance: &str, at: &str, listed: &str, panel: &[Value]) -> Value {
    let claude = Value::Str("claude".to_string());
    let by: HashMap<String, &Value> = panel
        .iter()
        .filter(|row| row.or("harness", &claude).text() == "claude")
        .map(|row| (row.at("pane").text(), row))
        .collect();
    let panes = listed.lines().filter(|l| !l.is_empty()).map(|line| {
        let f: Vec<&str> = line.split('\t').collect();
        let word = |i: usize| f.get(i).map_or(Value::Null, |s| Value::Str(s.to_string()));
        let row = by.get(&format!("{server}/{}", f[0]));
        let cwd = word(3);
        let none = Value::Str(String::new());
        Value::obj(vec![
            ("session", word(1)),
            ("window", word(2)),
            ("cwd", row.map_or(&cwd, |r| r.or("cwd", &cwd)).clone()),
            (
                "claude",
                row.map_or(&none, |r| r.or("session_id", &none)).clone(),
            ),
        ])
    });
    Value::obj(vec![
        ("server", Value::Str(server.to_string())),
        ("instance", Value::Str(instance.to_string())),
        ("at", Value::Str(at.to_string())),
        ("panes", Value::Arr(panes.collect())),
    ])
}

/// The recorded server is gone: keep its record for restore (lost.rs), and page.
fn world_lost(panes: &Path, server: &str) {
    use super::lost::{lost_merge, Kept};
    let (n, kept) = lost_merge(panes, server);
    match kept {
        // An unreadable old record restores nothing, so it is replaced, said aloud.
        Ok(Kept::Moved { replaced: true }) => logline(&format!(
            "tmux server {server}: the earlier lost record was unreadable and is replaced"
        )),
        Ok(_) => {}
        Err(e) => say(TOOL, &format!("tmux server {server}: lost record: {e}")),
    }
    logline(&format!(
        "tmux server {server} died with {n} conversation(s) on it"
    ));
    // A planned reboot (session-snapshot down) is not an outage: its `up` pages what came back.
    if planned_reboot() {
        return;
    }
    let title = format!("tmux {server} server died");
    let body = format!("{n} conversation(s) were on it. Reopen them: fleet-dispatch restore");
    let paged = run(
        &["agent-notify", "-p", "high", "-t", &title, &body],
        &Opt::default(),
    );
    if paged.code != 0 {
        say(TOOL, &format!("could not page: tmux server {server} died"));
    }
}

/// session-snapshot down's marker predates this boot, and the boot is under the window old. Bounded
/// both ways, so a down with no reboot yet, or a marker an `up` never cleared, still lets a real
/// server death page.
fn planned_reboot() -> bool {
    let marker = agent_core::store::env_dir("AGENT_MAINTENANCE", "maintenance");
    let Some(marked) = fs::metadata(marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
    else {
        return false;
    };
    let boot = fleet_base::env_set("FLEET_BOOT_TIME")
        .and_then(|v| v.parse().ok())
        .or_else(|| {
            text(Path::new("/proc/stat"))
                .lines()
                .find_map(|l| l.strip_prefix("btime "))
                .and_then(|v| v.trim().parse().ok())
        });
    boot.is_some_and(|b| planned(marked.as_secs() as i64, b, clock::now()))
}

/// The marker set at `marked` predates the boot at `boot`, and the boot is under the window old at `now`.
fn planned(marked: i64, boot: i64, now: i64) -> bool {
    marked < boot && now - boot < PLANNED_REBOOT_WINDOW_S
}

/// A walk that left wakes owed walks again once the wake budget has room.
fn restore_tick() {
    let owed = super::restore::owed_file();
    if !owed.exists() {
        return;
    }
    let waiting = || text(&owed).trim_end().to_string();
    let room = run(&["agent-core", "wake", "room"], &Opt::default());
    if room.code != 0 {
        let code = room.code;
        say(TOOL, &format!("restore: the wake budget is unreadable (agent-core wake room exit {code}), so {} still wait", waiting()));
        return;
    }
    if !room.out.trim().parse::<i64>().is_ok_and(|n| n > 0) {
        return;
    }
    if super::restore::start_walk() != 0 {
        say(TOOL, &format!("restore: could not start fleet-restore.service; {} still wait (fleet-dispatch restore)", waiting()));
    }
}

/// This minute's /proc/stat sample, kept for CPU_SPAN_MAX seconds in a file of this machine's.
fn cpu_sample() {
    let allow = cpu_set(&fleet_base::env_set("DISPATCH_CPUS_ALLOWED").unwrap_or_default());
    let stat =
        fleet_base::env_set("DISPATCH_PROC_STAT").unwrap_or_else(|| "/proc/stat".to_string());
    let Some(jiffies) = super::pace::cpu_jiffies(&text(Path::new(&stat)), &allow) else {
        return;
    };
    let file = path_or_home("DISPATCH_CPU_SAMPLES", ".cache/fleet-dispatch/cpu-samples");
    let _ = file.parent().map(fs::create_dir_all);
    let Some(old) = fleet_store::store::read_or_set_aside(&file) else {
        return;
    };
    let kept = samples(&old, clock::now(), &jiffies);
    report_write(&file, replace(&file, &kept));
}

/// The sample file: its lines still inside the span, then this one.
fn samples(old: &str, now: i64, jiffies: &str) -> String {
    let fresh = old.lines().filter(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() == 4 && f[0].parse::<i64>().is_ok_and(|t| now - t <= CPU_SPAN_MAX)
    });
    let mut out: String = fresh.map(|l| format!("{l}\n")).collect();
    out.push_str(&format!("{now} {jiffies}\n"));
    out
}

// --- the fleet's workers -----------------------------------------------------------------------

/// `fleet-dispatch <verb> --here [args...]` on each fleet worker but this machine, all at once, then
/// each one's output in roster order, each line prefixed with the worker's name. A worker's tmux
/// servers die on their own and only it can read them, so each keeps its own pane record and reopens
/// its own sessions; --here keeps it from fanning out again. 1, said, when a worker's own verb
/// failed. One that does not answer (ssh 255) is no failure: its record stays there for its own next
/// run. restore says it; the minute record (`quiet`) does not, or it would every minute.
fn on_workers(quiet: bool, names: &[String], verb: &str, rest: &[String], env: &Env) -> i32 {
    let host_run = hosts::host_run();
    let outs: Vec<Ran> = std::thread::scope(|s| {
        let calls: Vec<_> = names
            .iter()
            .map(|name| {
                let host_run = host_run.as_str();
                s.spawn(move || {
                    // The shell only joins the two streams, so a worker's lines keep their order.
                    let mut argv = vec!["sh", "-c", r#"exec "$@" 2>&1"#, "sh", host_run, name];
                    argv.extend([TOOL, verb, "--here"]);
                    argv.extend(rest.iter().map(String::as_str));
                    run(
                        &argv,
                        &Opt {
                            env,
                            ..Opt::default()
                        },
                    )
                })
            })
            .collect();
        calls
            .into_iter()
            .map(|c| c.join().unwrap_or_else(|_| Ran::none(1)))
            .collect()
    });
    let mut rc = 0;
    for (name, ran) in names.iter().zip(outs) {
        for line in ran.out.lines() {
            fleet_base::call::emit(format!("{name}: {line}"));
        }
        match ran.code {
            0 => {}
            255 if quiet => {}
            255 => say(
                TOOL,
                &format!("{verb}: {name} did not answer; its own record stays there"),
            ),
            code => {
                say(TOOL, &format!("{verb}: {name} exited {code}"));
                rc = 1;
            }
        }
    }
    rc
}

/// Take each worker's events into this machine's chain record. A worker keeps its own ingest.jsonl
/// and no worker can reach this machine over ssh, so what its sessions did to an item never reached
/// the record `notes log --steps` and `fleet-bench pipeline` read: 156 of the 184 items the
/// pipeline's drift counted on 2026-11-23 ran on razer-laptop. Best effort, as every chain event is.
fn worker_records(names: &[String], env: &Env) {
    // The wake lib's dispatch_worker_dir: the cursors here, the woke marks there.
    let dir = paths::state_dir("WORKER_RECORD_DIR", "fleet/worker-record");
    // One read at a time per cursor: a hand-run record beside the minute tick would import twice.
    let lock = fs::create_dir_all(&dir).and_then(|()| File::create(dir.join(".lock")));
    let Ok(lock) = lock else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }
    // All workers at once, so a sleeping laptop's ssh timeout is not added up.
    std::thread::scope(|s| {
        for name in names {
            let dir = &dir;
            s.spawn(move || worker_record_one(name, dir, env));
        }
    });
    pull_live(&dir, names, env);
    drop(lock);
}

/// One worker's read: its lines newer than the cursor, imported. A worker that does not answer is
/// quiet, its lines wait for the next read; a failed import is said, since it is the fault that
/// would leave the drift where it was.
fn worker_record_one(name: &str, dir: &Path, env: &Env) {
    let cursor = dir.join(name);
    let Some(cur) = fleet_store::store::read_or_set_aside(&cursor) else {
        return;
    };
    let secs = WORKER_RECORD_SECS.to_string();
    let read = r#"f="$HOME/.local/state/notes/ingest.jsonl"; [ -r "$f" ] && awk -v c="$1" 'substr($0, 8, length(c)) >= c' "$f""#;
    let host_run = hosts::host_run();
    let got = run(
        &[
            &host_run,
            name,
            "timeout",
            &secs,
            "sh",
            "-c",
            read,
            "_",
            cur.trim_end(),
        ],
        &Opt {
            quiet: true,
            env,
            ..Opt::default()
        },
    );
    if got.code != 0 {
        return;
    }
    let lines = format!("{}\n", got.out.trim_end_matches('\n'));
    let at = run(
        &["notes", "ingest", "import"],
        &Opt {
            stdin: Some(&lines),
            quiet: true,
            ..Opt::default()
        },
    );
    if at.code != 0 {
        say(TOOL, &format!("record: {name}: notes ingest import failed"));
        return;
    }
    let at = at.out.trim_end_matches('\n');
    if !at.is_empty() {
        report_write(&cursor, fs::write(&cursor, format!("{at}\n")));
    }
    worker_wake(name, &lines);
}

/// A close or an add on a worker wakes a kick here, as agent-queue's item_event does for one on this
/// machine. A worker's close wakes this machine's kick itself, at once (dispatch_wake_holder), and
/// marks it; this minute read wakes for an add, which this store has only once it pulls it, and for a
/// close whose call did not get here (ar-8320). The wake lib's dispatch_wake_worker keeps the newest
/// event woken for, since the import cursor repeats two hours of lines.
fn worker_wake(name: &str, lines: &str) {
    let Some((ns, ts)) = newest_event(lines) else {
        return;
    };
    let Ok(local) = fleet_base::checkout::local() else {
        return;
    };
    let lib = local
        .join("lib")
        .join(fleet_store::queue::itemevent::WAKE_LIB);
    let why = format!("record: {name} closed or queued an item ({ts})");
    let lib = lib.display().to_string();
    run(
        &["bash", &lib, "worker", name, &ns.to_string(), &why],
        &Opt::default(),
    );
}

/// The newest queue close or add of `lines`, as its epoch nanoseconds and its stamp. Compared as
/// instants, since a worker's offset changes with DST and ISO strings then misorder.
fn newest_event(lines: &str) -> Option<(i64, String)> {
    let queued = |v: &Value| {
        v.at("stage").text() == "queue"
            && (v.at("to").text() == "done"
                || v.at("action").text() == "item-added" && v.at("to").text() == "queued")
    };
    json::values(lines)
        .iter()
        .filter(|v| queued(v))
        .filter_map(|v| {
            let ts = v.at("ts").as_str()?;
            Some((epoch_ns(ts)?, ts.to_string()))
        })
        .max()
}

fn epoch_ns(ts: &str) -> Option<i64> {
    let secs = clock::stamp_epoch(ts)?;
    let fraction: String = ts
        .get(19..)
        .and_then(|r| r.strip_prefix('.'))
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .take(9)
        .collect();
    let nanos: i64 = format!("{fraction:0<9}").parse().ok()?;
    secs.checked_mul(1_000_000_000)?.checked_add(nanos)
}

// --- the dotfiles pulls ------------------------------------------------------------------------

/// A checkout one host still has to pull: `key` is pub or priv, `fails` the starts that failed.
#[derive(Clone, Debug, PartialEq)]
struct Pair {
    host: String,
    key: String,
    fails: u32,
}

impl Pair {
    fn line(&self) -> String {
        match self.fails {
            0 => format!("{} {}\n", self.host, self.key),
            n => format!("{} {} {n}\n", self.host, self.key),
        }
    }
}

/// The pairs of `pending` lines (`<host> <pub|priv> [fails]`) on a host of the roster, once each.
fn pending(lines: &str, hosts: &[String]) -> Vec<Pair> {
    let mut seen = HashSet::new();
    lines
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (host, key) = (f.next()?.to_string(), f.next()?.to_string());
            let fails = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            (hosts.contains(&host) && seen.insert((host.clone(), key.clone()))).then_some(Pair {
                host,
                key,
                fails,
            })
        })
        .collect()
}

/// The repos (`owner/name`, lowercased) a done line of `lines` names a PR of.
fn done_repos(lines: &str) -> HashSet<String> {
    lines
        .lines()
        .filter(|l| l.contains(r#""action":"done""#))
        .filter_map(json::parse)
        .filter(|v| v.at("action").text() == "done")
        .flat_map(|v| {
            let refs = v.at("pr").as_str().unwrap_or_default().to_lowercase();
            refs.split(' ')
                .filter_map(|w| w.split_once('#'))
                // A bare `#N` names no repo, and a checkout with no origin reads as "" too.
                .filter(|(repo, _)| !repo.is_empty())
                .map(|(repo, _)| repo.to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The stowed checkout of `key`: the path under $HOME stow serves, the same on every host.
fn stowed_rel(key: &str) -> &'static str {
    if key == "pub" {
        ".dotfiles"
    } else {
        ".dotfiles-private"
    }
}

/// This machine's checkout of `key` ($DOTFILES and $DOTFILES_PRIVATE point a sandbox at its own).
fn checkout(key: &str) -> String {
    let name = if key == "pub" {
        "DOTFILES"
    } else {
        "DOTFILES_PRIVATE"
    };
    path_or_home(name, stowed_rel(key)).display().to_string()
}

/// Take the record's rewind mark into `<dir>/pull.rewound`, keeping the lowest byte of both. Taken
/// by a rename before the size is read (an import that rewrites after it marks again for the next
/// read); pull.rewound goes once the offset is written, so a read killed in between leaves it.
#[allow(
    clippy::disallowed_methods,
    reason = "takes the rewind mark by moving it to a name of its own"
)]
fn take_rewind(ingest: &str, rewound: &Path) {
    let mark = format!(
        "{}.rewound",
        ingest.strip_suffix(".jsonl").unwrap_or(ingest)
    );
    // Read before the mark is taken: an unread pull.rewound leaves both for the next read.
    let Some(kept) = fleet_store::store::read_or_set_aside(rewound) else {
        return;
    };
    let taken = PathBuf::from(format!("{mark}.{}", std::process::id()));
    if fs::rename(&mark, &taken).is_err() {
        return;
    }
    let lowest = [kept, text(&taken)]
        .iter()
        .flat_map(|t| t.lines())
        .filter_map(|l| l.trim().parse::<u64>().ok())
        .min();
    if let Some(low) = lowest {
        if !report_write(rewound, replace(rewound, format!("{low}\n"))) {
            // not kept, so the mark goes back for the next read
            let _ = fs::rename(&taken, &mark);
            return;
        }
    }
    let _ = fs::remove_file(taken);
}

/// The complete lines of `path` from the offset on, and the offset the next read starts at. A line
/// still being appended is read whole then. A shrunk record is a rewritten one: read it again from
/// the start, pending dedupes the repeats.
fn appended(path: &str, off: u64) -> Option<(String, u64)> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let off = if off > size { 0 } else { off };
    file.seek(SeekFrom::Start(off)).ok()?;
    let mut bytes = Vec::new();
    file.take(size - off).read_to_end(&mut bytes).ok()?;
    let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    bytes.truncate(whole);
    Some((
        String::from_utf8_lossy(&bytes).into_owned(),
        off + whole as u64,
    ))
}

/// agent-land runs dotfiles-autopull only on the machine that merged, and stow serves each machine's
/// own checkouts, so a dotfiles PR merged on one host is live nowhere else: ~/.dotfiles-private sat
/// four merges behind on 2026-11-23 (ar-2453), and with razer-laptop holding the lease its own
/// landings never reached the workstation (ar-8165). The lease holder's record, once worker_records
/// imported every peer's lines, holds every host's `done` events, so it reads what was appended
/// since `pull.offset` (a byte offset, as an import appends lines with their own older ts; a
/// catch-up import that puts them in at their stamps' place leaves the lowest byte it rewrote in the
/// rewind mark, notes ingest.rs `rewound`) and marks each stowed checkout a done line names a PR of
/// as pending on every roster host, this one included. `pull.pending` keeps the pairs that did not
/// start: one whose host did not answer until it does, so a laptop asleep pulls once it is back,
/// any other for PULL_TRIES reads, each said. A host gone from the roster is dropped.
fn pull_live(dir: &Path, peers: &[String], env: &Env) {
    let ingest = paths::home_state_dir("DISPATCH_NOTES_INGEST", "notes/ingest.jsonl")
        .display()
        .to_string();
    let (ofile, pfile) = (dir.join("pull.offset"), dir.join("pull.pending"));
    let rewound = dir.join("pull.rewound");
    take_rewind(&ingest, &rewound);
    let Ok(size) = fs::metadata(&ingest).map(|m| m.len()) else {
        return;
    };
    // First read: start at the end; what landed before it is the shell-start pass's to bring.
    // Otherwise the bytes before the mark are as they were, so stepping back to it reads the lines
    // a catch-up import put in behind the offset.
    let offset = |p: &Path| text(p).trim().parse::<u64>().ok();
    let off = offset(&ofile).map_or(size, |o| offset(&rewound).map_or(o, |b| b.min(o)));
    let Some((lines, next)) = appended(&ingest, off) else {
        return;
    };
    let me = hosts::this_host();
    let mut hosts: Vec<String> = vec![me.clone()];
    hosts.extend(peers.iter().cloned());
    hosts.retain(|h| !h.is_empty());
    let mut queue = text(&pfile);
    let repos = done_repos(&lines);
    // Each checkout's origin costs a git spawn: none on the ticks where nothing landed.
    let keys: &[&str] = if repos.is_empty() {
        &[]
    } else {
        &["pub", "priv"]
    };
    for key in keys {
        let repo = agent_core::forge::remote::origin_repo(&checkout(key)).to_lowercase();
        if repos.contains(&repo) {
            queue.extend(hosts.iter().map(|h| format!("{h} {key}\n")));
        }
    }
    let pairs = pending(&queue, &hosts);
    // Written before the launches, so a record killed mid-launch leaves them pending, not lost.
    keep_pending(&pfile, &pairs);
    if fs::write(&ofile, format!("{next}\n")).is_ok() {
        let _ = fs::remove_file(&rewound);
    }
    let codes: Vec<i32> = std::thread::scope(|s| {
        let starts: Vec<_> = pairs
            .iter()
            .map(|p| {
                let here = p.host == me;
                s.spawn(move || pull_one(p, here, env))
            })
            .collect();
        starts.into_iter().map(|c| c.join().unwrap_or(1)).collect()
    });
    let kept: Vec<Pair> = pairs
        .into_iter()
        .zip(codes)
        .filter_map(|(pair, rc)| retry(pair, rc))
        .collect();
    keep_pending(&pfile, &kept);
}

/// The pairs still to start, one line each, in the pending file; a failed write is said.
fn keep_pending(pfile: &Path, pairs: &[Pair]) {
    report_write(
        pfile,
        fs::write(pfile, pairs.iter().map(Pair::line).collect::<String>()),
    );
}

/// The pair a start's exit leaves pending, said when it failed on a host that answered.
fn retry(mut pair: Pair, rc: i32) -> Option<Pair> {
    match rc {
        0 => return None,
        // A host that did not answer is asleep or away: tried on every read until it does, quietly.
        255 => return Some(pair),
        _ => {}
    }
    pair.fails += 1;
    let (key, host, fails) = (&pair.key, &pair.host, pair.fails);
    if fails < PULL_TRIES {
        say(TOOL, &format!("record: dotfiles-autopull of {key} on {host} failed to start (rc {rc}); the next read tries again"));
        return Some(pair);
    }
    let rel = stowed_rel(key);
    say(TOOL, &format!("record: dotfiles-autopull of {key} on {host} failed to start {fails} times (rc {rc}); dropped; run there: dotfiles-autopull --now ~/{rel}"));
    None
}

/// Start `dotfiles-autopull --now <checkout> --bg` on the pair's host; the launch's exit (255: the
/// host did not answer). On a peer the checkout is named under that host's $HOME, and the pass is
/// backgrounded there too: with no setsid (macOS) --bg runs it inline and would hold this read.
fn pull_one(pair: &Pair, here: bool, env: &Env) -> i32 {
    if here {
        return pull_here(&checkout(&pair.key));
    }
    let start = r#"command -v dotfiles-autopull >/dev/null || exit 127
      nohup dotfiles-autopull --now "$HOME/$1" --bg </dev/null >/dev/null 2>&1 &"#;
    let host_run = hosts::host_run();
    let argv = [
        &host_run,
        &pair.host,
        "sh",
        "-c",
        start,
        "pull",
        stowed_rel(&pair.key),
    ];
    run(
        &argv,
        &Opt {
            quiet: true,
            mute: true,
            env,
            ..Opt::default()
        },
    )
    .code
}

/// This machine's pull, detached by sys::no_inherit: a stop that kills systemd-run before the
/// manager attaches it fails that scope, and the next read pulls again (ar-6516).
fn pull_here(dir: &str) -> i32 {
    let autopull = fleet_base::env_set("DOTFILES_AUTOPULL").unwrap_or_else(|| {
        fleet_base::checkout::local()
            .map(|l| l.join("bin/dotfiles-autopull").display().to_string())
            .unwrap_or_else(|_| "dotfiles-autopull".to_string())
    });
    let mut cmd = super::sys::no_inherit(&[&autopull, "--now", dir, "--bg"]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::spawn(&mut cmd)
        .and_then(|mut c| c.wait())
        .map(|s| s.code().unwrap_or(1))
        .unwrap_or(127)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, write, Scratch};

    #[test]
    fn a_world_joins_its_claude_panes_and_lists_the_rest_empty() {
        let panel = json::slurp(
            "{\"pane\":\"hub/%1\",\"session_id\":\"abc\",\"cwd\":\"/w\"}\n{\"pane\":\"hub/%2\",\"harness\":\"codex\",\"session_id\":\"x\"}",
            "panel",
        )
        .unwrap();
        let doc = world("hub", "7 8", "now", "%1\ts\tw\t/a\n%2\ts\tv\t/b\n", &panel);
        let panes = doc.at("panes").to_pretty();
        assert!(panes.contains("\"cwd\": \"/w\"") && panes.contains("\"claude\": \"abc\""));
        assert!(panes.contains("\"cwd\": \"/b\"") && !panes.contains("\"x\""));
    }

    #[test]
    fn the_newest_event_is_by_instant_not_by_string() {
        let lines = concat!(
            "{\"stage\":\"queue\",\"to\":\"done\",\"ts\":\"2026-11-01T01:50:00.000000001-07:00\"}\n",
            "{\"stage\":\"queue\",\"to\":\"queued\",\"action\":\"item-added\",\"ts\":\"2026-11-01T01:10:00-08:00\"}\n",
            "{\"stage\":\"queue\",\"to\":\"running\",\"ts\":\"2026-11-02T00:00:00-08:00\"}\n",
        );
        let (_, ts) = newest_event(lines).unwrap();
        assert_eq!(ts, "2026-11-01T01:10:00-08:00");
        // NEGATIVE CONTROL: a start on a worker frees no slot and adds nothing, so it wakes nothing.
        assert_eq!(newest_event(lines.lines().nth(2).unwrap()), None);
        assert_eq!(epoch_ns("1970-01-01T00:00:01.5Z"), Some(1_500_000_000));
    }

    #[test]
    fn pairs_dedupe_drop_gone_hosts_and_give_up_after_the_tries() {
        let hosts = ["a".to_string(), "b".to_string()];
        let pairs = pending("a pub 2\nb priv\na pub\ngone pub\n", &hosts);
        assert_eq!(pairs.len(), 2);
        assert_eq!(retry(pairs[0].clone(), 1), None);
        assert_eq!(retry(pairs[0].clone(), 255), Some(pairs[0].clone()));
        assert_eq!(retry(pairs[1].clone(), 1).unwrap().line(), "b priv 1\n");
    }

    #[test]
    fn a_read_stops_at_the_last_whole_line_and_restarts_a_shrunk_record() {
        let s = Scratch::new("record-appended");
        let file = s.0.join("ingest.jsonl");
        write(
            &file,
            "{\"action\":\"done\",\"pr\":\"O/R#1 o/s#2 #3\"}\nhalf",
        );
        let file = file.display().to_string();
        let (lines, next) = appended(&file, 999).unwrap();
        assert_eq!(next, lines.len() as u64);
        let mut repos: Vec<_> = done_repos(&lines).into_iter().collect();
        repos.sort();
        assert_eq!(repos, ["o/r", "o/s"]);
        assert_eq!(appended(&file, next).unwrap(), (String::new(), next));
    }

    #[test]
    fn a_rewind_mark_stays_until_its_lowest_byte_is_kept() {
        let s = Scratch::new("record-rewind");
        let ingest = s.0.join("ingest.jsonl").display().to_string();
        let (mark, rewound) = (s.0.join("ingest.rewound"), s.0.join("pull.rewound"));
        fs::write(&mark, "70\n").unwrap();
        fs::create_dir(&rewound).unwrap(); // there, and no file to read
        take_rewind(&ingest, &rewound);
        assert_eq!(text(&mark), "70\n");
        fs::remove_dir(&rewound).unwrap();
        fs::write(&rewound, "40\n").unwrap();
        take_rewind(&ingest, &rewound);
        assert_eq!(text(&rewound), "40\n");
        assert!(!mark.exists());
    }

    #[test]
    fn a_record_with_no_instance_names_none() {
        assert_eq!(recorded_instance(r#"{"panes":[]}"#), None);
        assert_eq!(recorded_instance(r#"{"instance":""}"#), None);
        assert_eq!(recorded_instance("half a rec"), None);
        assert_eq!(
            recorded_instance("{\"instance\":\"7 8\"}\n").as_deref(),
            Some("7 8")
        );
    }

    #[test]
    fn a_lost_server_is_the_planned_reboot_s_only_when_the_marker_predates_a_recent_boot() {
        let now = 1_000_000;
        // session-snapshot down 10 minutes ago, the boot 2 minutes ago: no page.
        assert!(planned(now - 600, now - 120, now));
        // A marker newer than the boot (down, no reboot yet) still pages.
        assert!(!planned(now, now - 3600, now));
        // A marker an `up` never cleared, before a boot past the window, pages too.
        assert!(!planned(now - 10_000, now - PLANNED_REBOOT_WINDOW_S, now));
    }

    #[test]
    fn samples_keep_the_span() {
        assert_eq!(
            samples("100 1 2 -\n699 1 2 -\nshort\n", 700, "3 4 -"),
            "699 1 2 -\n700 3 4 -\n"
        );
    }

    /// One minute's record of `hub`, whose server answers as INST (empty: none answers) with one pane, that of
    /// conversation ID; the pages it sent. `joined` false: agent-panel's list did not read.
    fn minute(panes: &Path, inst: &str, id: &str, joined: bool) -> Vec<String> {
        let s = Script::new();
        let gone = i32::from(inst.is_empty());
        s.env("FLEET_BOOT_TIME", "1")
            .on("tmux -L hub display-message", gone, inst, "")
            .ok("tmux -L hub list-panes", "%1\ts\tw\t/a\n")
            .ok("logger", "")
            .ok("agent-notify", "");
        let row = format!(r#"{{"pane":"hub/%1","session_id":"{id}"}}"#);
        let panel = json::slurp(&row, "panel").unwrap();
        record_world(panes, "hub", joined.then_some(panel.as_slice()));
        let paged = s.log().into_iter();
        paged.filter(|l| l.starts_with("agent-notify")).collect()
    }

    /// The conversation of the first pane FILE records, none when there is no such file.
    fn first(panes: &Path, file: &str) -> Option<String> {
        let doc = json::parse(&fs::read_to_string(panes.join(file)).ok()?)?;
        Some(doc.at("panes").items().first()?.at("claude").text())
    }

    #[test]
    fn a_dead_server_pages_once_and_its_last_record_is_kept_for_restore() {
        let d = Scratch::new("record-dead");
        assert!(minute(&d.0, "10 1000\n", "c1", true).is_empty());
        // a list that did not read keeps the last record
        assert!(minute(&d.0, "10 1000\n", "c2", false).is_empty());
        assert_eq!(first(&d.0, "hub.json").as_deref(), Some("c1"));
        // the death shows without the list too
        let paged = minute(&d.0, "", "c2", false);
        let died = "agent-notify -p high -t tmux hub server died 1 conversation(s) were on it";
        assert!(paged.len() == 1 && paged[0].starts_with(died), "{paged:?}");
        assert_eq!(first(&d.0, "hub.lost.json").as_deref(), Some("c1"));
        assert!(!d.0.join("hub.json").exists());
        assert!(minute(&d.0, "", "c2", true).is_empty());
    }

    #[test]
    fn a_restart_between_two_records_is_a_death_and_an_empty_one_keeps_the_lost_record() {
        let d = Scratch::new("record-restart");
        minute(&d.0, "10 1000\n", "c1", true);
        assert_eq!(minute(&d.0, "11 2000\n", "", true).len(), 1);
        assert_eq!(first(&d.0, "hub.lost.json").as_deref(), Some("c1"));
        assert_eq!(first(&d.0, "hub.json").as_deref(), Some(""));
        let paged = minute(&d.0, "", "", true);
        assert!(paged[0].contains("died 0 conversation(s)"), "{paged:?}");
        assert_eq!(first(&d.0, "hub.lost.json").as_deref(), Some("c1"));
        assert!(!d.0.join("hub.json").exists());
    }

    #[test]
    fn the_minute_record_walks_again_only_while_wakes_are_owed_and_the_budget_has_room() {
        let d = Scratch::new("record-tick");
        fs::create_dir_all(d.0.join("panes")).unwrap();
        let walked = |rc: i32, room: &str| {
            let s = Script::new();
            s.env("FLEET_DISPATCH_DIR", &d.0.to_string_lossy())
                .on("agent-core wake room", rc, room, "")
                .ok(
                    "systemctl --user start --no-block fleet-restore.service",
                    "",
                );
            restore_tick();
            s.count("systemctl") > 0
        };
        assert!(!walked(0, "3\n"));
        write(&d.0.join("panes/.restore-owed"), "2\n");
        assert!(walked(0, "3\n"));
        // no room, a budget that does not read and one that names no number start nothing
        for (rc, room) in [(0, "0\n"), (2, "3\n"), (0, "")] {
            assert!(!walked(rc, room), "{rc} {room:?}");
        }
    }
}
