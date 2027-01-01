//! Build limits and the queue against fixture hosts: a cgroup tree shaped as tests/helpers/slice.bash shapes one,
//! a meminfo, drop-ins and a build dir, each under a Scratch dir. A test that waits is driven by the turn's own
//! "waiting" line, sent on a channel, never by a clock.

use super::queue::{decide, scan, Seen};
use super::*;
use fleet_base::test_util::Scratch;
use std::fs::File;
use std::sync::mpsc;

const MIB: u64 = 1_048_576;

/// A host whose every input is under `t`: no slice limit until [`slice`] writes one, 32 GiB of RAM with 8 available,
/// two build CPUs (a runner has at least two), and a poll of 10 ms.
fn host(t: &Path) -> Host {
    put(
        &t.join("meminfo"),
        &format!(
            "MemTotal: {} kB\nMemAvailable: {} kB\n",
            32768 * 1024,
            8192 * 1024
        ),
    );
    Host {
        cgroup: t.join("cg"),
        meminfo: t.join("meminfo"),
        dropins: t.join("dropins"),
        dir: t.join("build"),
        mem_override: String::new(),
        cpus_override: "0-1".into(),
        bus: None,
        uid: 1000,
        poll: Duration::from_millis(10),
        lock_secs: 0,
    }
}

fn put(p: &Path, body: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    agent_core::files::replace(p, body).unwrap();
}

/// The user slice with `limit` MiB (None: max) and `used` MiB: 1000 MiB of inactive file cache and 500 of active,
/// 200 of that a live session's, so its room is limit - limit/8 - (used - 1500) - 200 MiB.
fn slice(h: &Host, limit: Option<u64>, used: u64) {
    let s = h.cgroup.join(format!("user.slice/user-{}.slice", h.uid));
    let user = s.join(format!("user@{}.service", h.uid));
    let live = user.join("app.slice/agent-a\\x2db.scope");
    fs::create_dir_all(&live).unwrap();
    put(
        &s.join("memory.max"),
        &limit.map_or("max".into(), |m| (m * MIB).to_string()),
    );
    put(&s.join("memory.current"), &(used * MIB).to_string());
    let stat = format!(
        "anon 1\ninactive_file {}\nactive_file {}\nslab_reclaimable 0\n",
        1000 * MIB,
        500 * MIB
    );
    put(&s.join("memory.stat"), &stat);
    put(&user.join("memory.stat"), &stat);
    put(
        &live.join("memory.stat"),
        &format!("anon 1\ninactive_file 0\nactive_file {}\n", 200 * MIB),
    );
}

/// Another build's ticket, held by the returned file as its build holds it.
fn hold(h: &Host, name: &str, line: &str) -> File {
    let p = h.dir.join("runs").join(name);
    put(&p, &format!("{line}\n"));
    let f = File::open(&p).unwrap();
    f.try_lock().unwrap();
    f
}

/// Let a lock go as another process's exit does: unlocked, since a child another test forks meanwhile shares the file.
fn free(f: File) {
    f.unlock().unwrap();
}

fn ask(need: u64, wait: i64) -> Ask {
    Ask {
        need,
        wait: Some(wait),
        ..Ask::default()
    }
}

/// A turn taken now, and what it said while it waited.
fn turn(h: &Host, a: &Ask) -> (Result<Turn, i32>, Vec<String>) {
    let mut said = Vec::new();
    let r = take(h, a, Ticket::Own, &mut |l| said.push(l.to_string()));
    (r, said)
}

/// What a turn on another thread ends with: its jobs and memory, or the exit it gave up with.
type Taken = std::thread::JoinHandle<Result<(u64, Option<u64>), i32>>;

/// A turn taken on another thread: the first line it says, then its result once the test lets it through.
fn waiting(h: &Host, a: Ask) -> (String, Taken) {
    let (tx, rx) = mpsc::channel();
    let h = h.clone();
    let j = std::thread::spawn(move || {
        take(&h, &a, Ticket::Own, &mut |l| {
            let _ = tx.send(l.to_string());
        })
        .map(|t| (t.jobs, t.mem))
    });
    (rx.recv().unwrap(), j)
}

fn os(w: &[&str]) -> Vec<OsString> {
    words(w)
}

#[test]
fn a_need_is_named_by_its_kind_or_a_number() {
    assert_eq!(need_of("release"), Some(NEED_MB));
    assert_eq!(need_of("test"), Some(TEST_NEED_MB));
    assert_eq!(need_of("light"), Some(LIGHT_MB));
    assert_eq!(need_of("2048"), Some(2048));
    assert_eq!(need_of("big"), None);
    assert_eq!(need_of("-1"), None);
}

#[test]
fn each_exit_says_why_the_build_did_not_run() {
    assert_eq!(why(75), "other builds held the host's build jobs");
    assert_eq!(why(76), "the user slice had no room for a build");
    assert_eq!(why(1), "the build's turn could not be taken (exit 1)");
}

#[test]
fn cargo_fmt_and_rustfmt_compile_nothing_and_cargo_build_does() {
    assert!(compiles_nothing(&os(&["cargo", "fmt", "--", "--check"])));
    assert!(compiles_nothing(&os(&["cargo", "+nightly", "fmt"])));
    assert!(compiles_nothing(&os(&["/usr/bin/rustfmt", "a.rs"])));
    assert!(!compiles_nothing(&os(&["cargo", "build", "--release"])));
    assert!(!compiles_nothing(&os(&["cargo", "+nightly", "test"])));
    assert!(!compiles_nothing(&[]));
}

#[test]
fn jobs_are_half_the_cpus_capped_by_the_memory_budget_and_never_0() {
    // ar-11107: 8 CPUs give 4 jobs; 6500 MiB holds 2 of JOB_MB; 1000 MiB still gives 1.
    assert_eq!(jobs_of(8, Some(65000), None), 4);
    assert_eq!(jobs_of(8, Some(6500), None), 2);
    assert_eq!(jobs_of(8, Some(1000), None), 1);
    assert_eq!(jobs_of(1, None, None), 1);
    // No more than the turn gave it.
    assert_eq!(jobs_of(8, None, Some(3)), 3);
}

#[test]
fn an_allowed_cpus_list_counts_its_cpus() {
    assert_eq!(crate::node::cpuset_len("2-3,8"), Some(3));
    assert_eq!(crate::node::cpuset_len("2-11,18-27"), Some(20));
    assert_eq!(crate::node::cpuset_len("0"), Some(1));
    assert_eq!(crate::node::cpuset_len(""), None);
}

#[test]
fn a_builds_cpus_are_the_agent_cpus_all_drop_ins_agree_on() {
    let t = Scratch::new("build-cpus");
    let mut h = host(&t);
    h.cpus_override.clear();
    let dropin = |unit: &str, cpus: &str| {
        put(
            &h.dropins.join(format!("{unit}.d/50-agent-cpus.conf")),
            &format!("[Slice]\nAllowedCPUs={cpus}\n"),
        )
    };
    // ar-10762: none, then two that agree.
    assert_eq!(h.cpus(), "");
    dropin("app-agentctl.slice", "2-3");
    dropin("agent-web.service", "2-3");
    assert_eq!(h.cpus(), "2-3");
    // Negative control: drop-ins that disagree (the role mid-change) leave the build on every CPU.
    dropin("agent-web.service", "2-5");
    assert_eq!(h.cpus(), "");
    // A list set by hand wins, and one that is not a cpu list is none.
    h.cpus_override = "4-5".into();
    assert_eq!(h.cpus(), "4-5");
    h.cpus_override = "all; rm".into();
    assert_eq!(h.cpus(), "");
}

#[test]
fn the_room_is_the_limit_less_an_eighth_what_cannot_come_back_and_live_cache() {
    let t = Scratch::new("build-free");
    let h = host(&t);
    assert_eq!(h.free_mb(), None);
    // hp-victus's 9 GiB slice at the 07:54 kill: 9216 - 1152 - 6656 - 200.
    slice(&h, Some(9216), 8156);
    assert_eq!(h.free_mb(), Some(1208));
    // A slice fuller than its limit has none.
    slice(&h, Some(1000), 5000);
    assert_eq!(h.free_mb(), Some(0));
    slice(&h, None, 8156);
    assert_eq!(h.free_mb(), None);
}

#[test]
fn a_budget_is_half_the_slice_when_under_half_the_ram_raised_to_its_need_and_held_to_its_room() {
    let t = Scratch::new("build-mem");
    let mut h = host(&t);
    // ar-11029: 32 GiB of RAM is 16384 of budget, a 1000 MiB slice 500.
    slice(&h, Some(1000), 0);
    assert_eq!(h.mem_mb(None, None), Some(500));
    // hc-2392: a light step's scope holds its need in the room its turn found, never the half.
    assert_eq!(h.mem_mb(Some(LIGHT_MB), Some(2175)), Some(LIGHT_MB));
    // A 6 GiB slice's half is under rustc's peak: the need wins.
    slice(&h, Some(6144), 0);
    assert_eq!(h.mem_mb(Some(NEED_MB), None), Some(NEED_MB));
    // Negative controls: no limit, one looser than the RAM, and a budget set by hand.
    slice(&h, None, 0);
    assert_eq!(h.mem_mb(None, None), Some(16384));
    slice(&h, Some(4 * 16384 * 2), 0);
    assert_eq!(h.mem_mb(None, None), Some(16384));
    slice(&h, Some(1000), 0);
    h.mem_override = "6500".into();
    assert_eq!(h.mem_mb(None, None), Some(6500));
    assert_eq!(session_jobs(&h), jobs_of(h.ncpus(), Some(6500), None));
    // macOS: no meminfo and no slice gives no number, and the build runs unbounded.
    h.mem_override.clear();
    h.meminfo = t.join("none");
    slice(&h, None, 0);
    assert_eq!(h.mem_mb(Some(NEED_MB), None), None);
}

#[test]
fn a_running_tickets_promise_counts_less_what_its_scope_holds() {
    let (a, now) = (
        Ask {
            need: NEED_MB,
            ..Ask::default()
        },
        1_000_000,
    );
    let mut s = Seen::default();
    scan(
        &mut s,
        "run 3532 1 3532 4 build-1-2 0",
        |u| if u == "build-1-2" { 3000 } else { 0 },
        &a,
        now,
        now,
    );
    scan(&mut s, "run 3532 1 5000 2 build-1-3 1", |_| 0, &a, now, now);
    assert_eq!(
        s,
        Seen {
            owed: 532 + 5000,
            used: 6,
            runs: 2,
            deploy: true,
            ..Seen::default()
        }
    );
}

#[test]
fn a_waiting_next_build_is_kept_by_every_build_but_an_older_next_one() {
    let now = 1_000_000;
    let hub = format!("wait 1024 {} 1", now - 5);
    let mut s = Seen::default();
    scan(&mut s, &hub, |_| 0, &Ask::default(), now, now);
    assert_eq!(s.hub, Some(1024));
    // A next build younger than it waits on it too; one that asked first does not.
    let mut s = Seen::default();
    scan(
        &mut s,
        &hub,
        |_| 0,
        &Ask {
            next: true,
            ..Ask::default()
        },
        now,
        now,
    );
    assert_eq!(s.hub, Some(1024));
    let mut s = Seen::default();
    scan(
        &mut s,
        &hub,
        |_| 0,
        &Ask {
            next: true,
            ..Ask::default()
        },
        now - 10,
        now,
    );
    assert_eq!(s.hub, None);
}

#[test]
fn a_build_waiting_past_its_turn_is_kept_by_younger_builds_but_not_by_a_next_one() {
    let now = 1_000_000;
    let old = format!("wait 5002 {} 0", now - 660);
    let mut s = Seen::default();
    scan(&mut s, &old, |_| 0, &Ask::default(), now, now);
    assert_eq!(s.old, Some((now - 660, 5002)));
    let mut s = Seen::default();
    scan(
        &mut s,
        &old,
        |_| 0,
        &Ask {
            next: true,
            ..Ask::default()
        },
        now,
        now,
    );
    assert_eq!(s.old, None);
    // Not yet past it: nothing kept.
    let mut s = Seen::default();
    scan(
        &mut s,
        &format!("wait 5002 {} 0", now - 60),
        |_| 0,
        &Ask::default(),
        now,
        now,
    );
    assert_eq!(s.old, None);
    // A next build waiting past it is kept once, as the hub's, not again as the oldest.
    let mut s = Seen::default();
    scan(
        &mut s,
        &format!("wait 1024 {} 1", now - 660),
        |_| 0,
        &Ask::default(),
        now,
        now,
    );
    assert_eq!((s.hub, s.old), (Some(1024), None));
}

#[test]
fn running_builds_that_hold_every_job_hold_the_next_build_back() {
    let a = Ask {
        need: NEED_MB,
        ..Ask::default()
    };
    let s = Seen {
        used: 9999,
        runs: 1,
        ..Seen::default()
    };
    assert_eq!(
        decide(8, &s, None, false, &a, 0),
        Err((
            NO_JOB,
            "1 running builds hold the host's 8 build jobs".into()
        ))
    );
    // ar-12119: with the hub's build waiting, it says so.
    let s = Seen {
        used: 7,
        runs: 1,
        hub: Some(1024),
        ..Seen::default()
    };
    assert_eq!(
        decide(8, &s, None, false, &a, 0),
        Err((
            NO_JOB,
            "1 running builds hold the host's 8 build jobs, the hub's build goes first".into()
        ))
    );
}

#[test]
fn the_deploy_takes_half_the_jobs_and_any_other_build_half_of_what_is_left() {
    let a = Ask {
        need: NEED_MB,
        ..Ask::default()
    };
    // The deploy never waits on it, and takes half the jobs.
    let deploy = Ask {
        first: true,
        ..a.clone()
    };
    assert_eq!(
        decide(8, &Seen::default(), None, false, &deploy, 0),
        Ok((4, None))
    );
    // Any other build takes half of what is left, at most half (ar-12259).
    assert_eq!(
        decide(
            8,
            &Seen {
                used: 4,
                runs: 1,
                ..Seen::default()
            },
            None,
            false,
            &a,
            0
        ),
        Ok((2, None))
    );
    assert_eq!(
        decide(
            8,
            &Seen {
                used: 2,
                runs: 1,
                ..Seen::default()
            },
            None,
            false,
            &a,
            0
        ),
        Ok((3, None))
    );
}

#[test]
fn a_build_leaves_the_claiming_deploy_and_the_hub_their_need_and_says_so() {
    let a = Ask {
        need: NEED_MB,
        ..Ask::default()
    };
    // ar-11632: 9216 - 1152 - 3500 - 200 = 4364 of room, 3532 kept for the deploy.
    assert_eq!(
        decide(8, &Seen::default(), Some(4364), true, &a, 0),
        Err((NO_ROOM, "a build needs 3532 MiB and the user slice has 832 MiB of room, the deploy's build goes first".into()))
    );
    // ar-12390: the hub's need is kept too; a build that leaves it its 1024 starts.
    let s = Seen {
        used: 6,
        runs: 1,
        hub: Some(1024),
        ..Seen::default()
    };
    let big = Ask {
        need: 4000,
        ..Ask::default()
    };
    assert_eq!(
        decide(8, &s, Some(4500), false, &big, 0),
        Err((NO_ROOM, "a build needs 4000 MiB and the user slice has 3476 MiB of room, the hub's build goes first".into()))
    );
    assert_eq!(
        decide(8, &s, Some(5024), false, &big, 0),
        Ok((1, Some(4000)))
    );
    // An old waiter's is kept and named with its wait.
    let s = Seen {
        old: Some((100, 5002)),
        ..Seen::default()
    };
    assert_eq!(
        decide(8, &s, Some(6000), false, &a, 760),
        Err((NO_ROOM, "a build needs 3532 MiB and the user slice has 998 MiB of room, a build waiting 660s goes first".into()))
    );
}

#[test]
fn room_counts_promises_running_builds_do_not_hold_yet_and_a_promise_is_a_need_per_job() {
    let a = Ask {
        need: NEED_MB,
        ..Ask::default()
    };
    let s = Seen {
        owed: 7064,
        used: 6,
        runs: 2,
        ..Seen::default()
    };
    assert_eq!(
        decide(8, &s, Some(8000), false, &a, 0),
        Err((NO_ROOM, "a build needs 3532 MiB and the user slice has 936 MiB of room beside 7064 MiB promised to 2 running builds".into()))
    );
    // Its promise: a need per job, at most the room.
    assert_eq!(
        decide(8, &Seen::default(), Some(8000), false, &a, 0),
        Ok((4, Some(8000)))
    );
    assert_eq!(
        decide(8, &Seen::default(), Some(20000), false, &a, 0),
        Ok((4, Some(4 * NEED_MB)))
    );
    // A light build is promised NEED_MB a job, never less.
    let light = Ask {
        need: LIGHT_MB,
        ..Ask::default()
    };
    assert_eq!(
        decide(2, &Seen::default(), Some(20000), false, &light, 0),
        Ok((1, Some(NEED_MB)))
    );
}

#[test]
fn on_a_slice_with_no_limit_the_first_build_never_waits_and_the_next_fit_in_mem_available() {
    let t = Scratch::new("build-nolimit");
    let mut h = host(&t);
    slice(&h, None, 0);
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    let first = r.unwrap();
    assert!(said.is_empty(), "{said:?}");
    let line = fs::read_to_string(&first.ticket).unwrap();
    let f: Vec<&str> = line.split_whitespace().collect();
    // Promised half the RAM: no limit holds it to less.
    assert_eq!(
        (f[0], f[1], f[3], f[4], f[6]),
        ("run", "3532", "16384", "1", "0")
    );
    assert_eq!(Some(f[5]), first.unit.as_deref());
    assert!(f[5].starts_with("build-"), "{line}");
    let read = Turn::read(&first.ticket).unwrap();
    assert_eq!(
        (read.jobs, read.mem, read.unit.as_deref()),
        (1, Some(16384), first.unit.as_deref())
    );
    // Its ticket goes with its turn.
    let ticket = first.ticket.clone();
    drop(first);
    assert!(!ticket.exists());
    // ar-12259: one build runs, promised 5000 MiB it does not hold yet, and 8192 are available.
    let held = hold(&h, "held", &format!("run 0 {} 5000 0 - 0", queue_now()));
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    assert_eq!(r.err(), Some(NO_ROOM));
    assert_eq!(said, ["waiting for memory: a build needs 3532 MiB and the user slice has 3192 MiB of room beside 5000 MiB promised to 1 running builds"]);
    // Negative control: with 16 GiB available it fits beside it.
    put(
        &h.meminfo,
        &format!(
            "MemTotal: {} kB\nMemAvailable: {} kB\n",
            32768 * 1024,
            16384 * 1024
        ),
    );
    assert!(turn(&h, &ask(NEED_MB, 0)).0.is_ok());
    free(held);
    // A dead build's ticket is swept by the next admission.
    h.mem_override = "6500".into();
    assert!(turn(&h, &ask(NEED_MB, 0)).0.is_ok());
    assert!(!h.dir.join("runs/held").exists());
}

#[test]
fn a_build_waits_for_room_starts_when_a_session_frees_it_and_gives_up_at_its_limit() {
    let t = Scratch::new("build-room");
    let mut h = host(&t);
    h.mem_override = "6500".into();
    // ar-11029: 9216 - 1152 - 6656 - 200 = 1208 MiB, under what a build needs.
    slice(&h, Some(9216), 8156);
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    assert_eq!(r.err(), Some(NO_ROOM));
    assert_eq!(
        said,
        ["waiting for memory: a build needs 3532 MiB and the user slice has 1208 MiB of room"]
    );
    assert_eq!(fs::read_dir(h.dir.join("runs")).unwrap().count(), 0);
    // A step that compiles nothing needs less, and starts in the same room.
    assert!(turn(&h, &ask(LIGHT_MB, 0)).0.is_ok());
    // It waits, and starts once a session frees room: 3564, held to its need on the two CPUs.
    let (first, j) = waiting(&h, ask(NEED_MB, 600));
    assert_eq!(
        first,
        "waiting for memory: a build needs 3532 MiB and the user slice has 1208 MiB of room"
    );
    slice(&h, Some(9216), 5800);
    assert_eq!(j.join().unwrap(), Ok((1, Some(3532))));
}

#[test]
fn builds_that_fit_run_side_by_side_and_one_that_does_not_waits_until_one_ends() {
    let t = Scratch::new("build-side");
    let mut h = host(&t);
    h.mem_override = "3532".into();
    // ar-12259: room for two builds of 3532 MiB and not three: 9216 - 1152 - (1364 - 1500) - 200 = 8000.
    slice(&h, Some(9216), 1364);
    let now = queue_now();
    let one = hold(
        &h,
        "build-1-1",
        &format!("run 3532 {now} 3532 0 build-1-1 0"),
    );
    let _two = hold(
        &h,
        "build-1-2",
        &format!("run 3532 {now} 3532 0 build-1-2 0"),
    );
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    assert_eq!(r.err(), Some(NO_ROOM));
    assert_eq!(said, ["waiting for memory: a build needs 3532 MiB and the user slice has 936 MiB of room beside 7064 MiB promised to 2 running builds"]);
    // What their scopes already hold is no longer owed: at 3000 MiB each, 1064 are, and a third fits.
    let s = h.slice().unwrap();
    for u in ["build-1-1", "build-1-2"] {
        put(
            &s.join(format!("app.slice/{u}.scope/memory.current")),
            &(3000 * MIB).to_string(),
        );
    }
    assert_eq!(h.unit_mb("build-1-1"), 3000);
    assert!(turn(&h, &ask(NEED_MB, 0)).0.is_ok());
    fs::remove_dir_all(s.join("app.slice")).unwrap();
    // A third waits; the first ends, its ticket goes, and the third takes its turn.
    let (first, j) = waiting(&h, ask(NEED_MB, 600));
    assert_eq!(first, "waiting for memory: a build needs 3532 MiB and the user slice has 936 MiB of room beside 7064 MiB promised to 2 running builds");
    drop(one);
    assert_eq!(j.join().unwrap(), Ok((1, Some(3532))));
}

#[test]
fn a_waiting_build_takes_its_job_once_a_running_build_ends() {
    let t = Scratch::new("build-job");
    let h = host(&t);
    let held = hold(&h, "held", &format!("run 0 {} 0 9999 - 0", queue_now()));
    let (r, said) = turn(&h, &ask(LIGHT_MB, 0));
    assert_eq!(r.err(), Some(NO_JOB));
    assert_eq!(
        said,
        ["waiting for a build job: 1 running builds hold the host's 2 build jobs"]
    );
    let (first, j) = waiting(&h, ask(LIGHT_MB, 600));
    assert_eq!(
        first,
        "waiting for a build job: 1 running builds hold the host's 2 build jobs"
    );
    free(held);
    assert!(j.join().unwrap().is_ok());
}

#[test]
fn while_the_deploy_holds_its_claim_another_build_leaves_it_room_and_the_deploy_builds_first() {
    let t = Scratch::new("build-claim");
    let h = host(&t);
    // ar-11632: 9216 - 1152 - 3500 - 200 = 4364 of room, for one build.
    slice(&h, Some(9216), 5000);
    put(&h.dir.join("build.first"), "");
    let claim = File::open(h.dir.join("build.first")).unwrap();
    claim.try_lock_shared().unwrap();
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    assert_eq!(r.err(), Some(NO_ROOM));
    assert_eq!(said, ["waiting for memory: a build needs 3532 MiB and the user slice has 832 MiB of room, the deploy's build goes first"]);
    // The deploy takes its turn at once, with half the build jobs, and marks its ticket the deploy's.
    let deploy = turn(
        &h,
        &Ask {
            first: true,
            ..ask(NEED_MB, 0)
        },
    )
    .0
    .unwrap();
    assert_eq!(deploy.jobs, 1);
    assert!(fs::read_to_string(&deploy.ticket)
        .unwrap()
        .trim_end()
        .ends_with(" 1"));
    drop(deploy);
    // Negative control: with no claim held, a build takes its turn and says nothing.
    free(claim);
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    assert!(r.is_ok() && said.is_empty(), "{said:?}");
}

#[test]
fn a_holder_of_build_lock_keeps_no_build_out_of_the_queue() {
    let t = Scratch::new("build-lock");
    let h = host(&t);
    put(&h.dir.join("build.lock"), "");
    // ar-12259: a build on the code before tickets holds build.lock for its whole run.
    let lock = File::open(h.dir.join("build.lock")).unwrap();
    lock.try_lock().unwrap();
    let (r, said) = turn(&h, &ask(NEED_MB, 0));
    assert_eq!(r.err(), Some(NO_JOB));
    assert_eq!(
        said,
        ["waiting for a build job: other builds were being admitted"]
    );
    assert_eq!(fs::read_dir(h.dir.join("runs")).unwrap().count(), 0);
    // Negative control: with the lock free the same build starts.
    free(lock);
    assert!(turn(&h, &ask(NEED_MB, 0)).0.is_ok());
}

#[test]
fn a_shell_held_ticket_is_the_shells_after_the_turn() {
    use std::os::fd::IntoRawFd;
    let t = Scratch::new("build-fd");
    let h = host(&t);
    fs::create_dir_all(h.dir.join("runs")).unwrap();
    let dot = h.dir.join("runs/.build-7-7");
    let shell = File::create(&dot).unwrap();
    // The shell's copy stays open; this process's copy is the one the turn takes and closes.
    let fd = shell.try_clone().unwrap().into_raw_fd();
    let turn = take(
        &h,
        &ask(NEED_MB, 0),
        Ticket::Fd(fd, dot.clone()),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(turn.ticket, h.dir.join("runs/build-7-7"));
    drop(turn);
    // Still held, by the shell's open file, and still in the queue.
    assert!(File::open(h.dir.join("runs/build-7-7"))
        .unwrap()
        .try_lock()
        .is_err());
    free(shell);
    assert!(File::open(h.dir.join("runs/build-7-7"))
        .unwrap()
        .try_lock()
        .is_ok());
    // A descriptor on some other file is refused, and its ticket is never entered.
    let other = File::create(t.join("other")).unwrap().into_raw_fd();
    let dot = h.dir.join("runs/.build-8-8");
    File::create(&dot).unwrap();
    assert_eq!(
        take(&h, &ask(NEED_MB, 0), Ticket::Fd(other, dot), &mut |_| {}).err(),
        Some(1)
    );
    assert!(!h.dir.join("runs/build-8-8").exists());
}

#[test]
fn a_build_argv_caps_its_jobs_by_its_turn_and_runs_idle() {
    let t = Scratch::new("build-argv");
    let h = host(&t);
    let turn = Turn::read(&{
        let p = t.join("ticket");
        put(&p, "run 3532 1 0 2 - 0\n");
        p
    })
    .unwrap();
    // No promise and no bus: no scope, whatever systemd-run this host has.
    let argv = h.argv(&turn, Some(8), &os(&["cargo", "build"]));
    assert_eq!(
        argv[..4],
        os(&["env", "CARGO_BUILD_JOBS=2", "nice", "-n"])[..]
    );
    assert_eq!(argv[argv.len() - 2..], os(&["cargo", "build"])[..]);
    assert!(!argv.iter().any(|a| a == "systemd-run"));
    assert_eq!(idle(&os(&["x"]))[..3], os(&["nice", "-n", "19"])[..]);
}

fn queue_now() -> i64 {
    agent_core::now_secs() as i64
}
