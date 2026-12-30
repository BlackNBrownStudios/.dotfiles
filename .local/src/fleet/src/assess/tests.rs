//! fleet-assess: the verdict is the whole decision the overseer and the sentinel probe act on, so it is
//! pinned with numbers here rather than with a hot machine; the rows, gate, textfile, GitHub and fleet
//! lines each from a fixture. The probes end to end: tests/unit/fleet_assess.bats.

use super::fleet::{busy_line, cap_argv, cap_line, cap_probe, lines};
use super::gate::{parse_runs, Gate};
use super::gh::{budget, callers, callers_report, wf_bucket};
use super::rows::{blocked_pick, classify, d_threads, pane_of, pick, tmux_env, Pick};
use super::textfile::{body, gate_lines, run_units, write, Facts};
use super::*;
use crate::clock::{local_clock, local_day};
use crate::test_util::calls::Script;
use agent_core::forge::remote::Hosts;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The default marks, cpu-temp.sh's 95 and 100 C included.
fn marks() -> Marks {
    let m = |s: &str| s.to_string();
    Marks {
        hold_x: m("1.75"),
        clear_x: m("1"),
        hold_mem: m("10"),
        clear_mem: m("25"),
        hold_stall: m("20"),
        clear_stall: m("5"),
        extreme: m("3"),
        hot: m("95"),
        crit: m("100"),
    }
}

/// The verdict on 24 cores with stall `s`.
fn vs(l: &str, t: &str, m: f64, held: bool, s: &str) -> String {
    verdict(l, 24.0, t, m, held, s, &marks())
}

/// The verdict word on 24 cores, no stall.
fn v(l: &str, t: &str, m: f64, held: bool) -> String {
    vs(l, t, m, held, "").split(' ').next().unwrap().into()
}

/// A fresh scratch dir for one test.
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fleet-assess-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sh(dir: &Path, args: &[&str]) {
    let ok = crate::output(
        Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
            .arg(dir)
            .args(args),
    )
    .unwrap();
    assert!(
        ok.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

/// Each git command in turn, in `dir`.
fn shs(dir: &Path, cmds: &[&[&str]]) {
    cmds.iter().for_each(|c| sh(dir, c));
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[test]
fn verdict_load_lines() {
    // the 2026-10-23 incident (load 96 on 24 cores); 1.75x exactly holds; the 2026-10-26 miss (46.5)
    assert!(vs("96", "95.8", 60.0, false, "").starts_with("HOLD load 4.0x"));
    assert_eq!(
        (v("42", "80", 60.0, false), v("41.9", "80", 60.0, false)),
        ("HOLD".into(), "OK".into())
    );
    assert_eq!(v("46.5", "92.4", 57.0, false), "HOLD");
    // Tctl in the 90s at low load is OK (Zen 4 boosts to 95); at the throttle point saturated it holds
    assert_eq!(v("5", "93", 60.0, false), "OK");
    assert_eq!(
        (v("36", "95", 60.0, false), v("35.9", "95", 60.0, false)),
        ("HOLD".into(), "OK".into())
    );
    assert_eq!(v("5", "-", 60.0, false), "OK");
    let one = Marks {
        hold_x: "1".into(),
        ..marks()
    };
    assert!(verdict("30", 24.0, "60", 60.0, false, "", &one).starts_with("HOLD"));
}

#[test]
fn verdict_memory_and_stall() {
    assert!(vs("5", "60", 8.0, false, "").starts_with("HOLD memory 8%"));
    // load names the verdict first; with its mark out of reach memory and temperature still hold
    assert!(vs("72", "60", 8.0, false, "").starts_with("HOLD load 3.0x"));
    let far = Marks {
        hold_x: "1000000".into(),
        ..marks()
    };
    let f = |t: &str, m: f64| verdict("72", 24.0, t, m, false, "", &far);
    assert!(f("60", 8.0).starts_with("HOLD memory 8%"));
    assert!(f("99", 60.0).starts_with("HOLD tctl 99"));
    assert!(f("60", 60.0).starts_with("OK load 3.0x"));
    // the 2026-11-06 miss: 48% free, swapping into zram
    assert!(vs("5", "60", 48.0, false, "35").starts_with("HOLD memory stall 35.0%"));
    assert!(vs("5", "60", 48.0, false, "20").starts_with("HOLD"));
    assert!(vs("5", "60", 48.0, false, "19.9").starts_with("OK"));
    assert!(vs("5", "60", 48.0, false, "0.1").starts_with("OK"));
    assert!(vs("10", "80", 60.0, true, "10").starts_with("HOLD"));
    assert!(vs("10", "80", 60.0, true, "4.9").starts_with("CLEAR"));
    assert!(vs("10", "80", 60.0, true, "12").starts_with("HOLD held, memory stall 12.0%"));
    let psi = "some avg10=12.34 avg60=1.00 avg300=0.00 total=1\nfull avg10=3.21 avg60=0.00 avg300=0.00 total=1\n";
    assert_eq!(
        (mem_stall(Some(psi)), mem_stall(None)),
        ("12.34".into(), "0".into())
    );
    assert_eq!(mem_pct("MemTotal: 200 kB\nMemAvailable: 50 kB\n"), 25);
}

#[test]
fn verdict_held_and_critical() {
    assert_eq!(
        (v("30", "80", 60.0, true), v("30", "80", 60.0, false)),
        ("HOLD".into(), "OK".into())
    );
    assert_eq!(
        (v("23", "80", 60.0, true), v("23", "80", 60.0, false)),
        ("CLEAR".into(), "OK".into())
    );
    assert_eq!(v("10", "80", 20.0, true), "HOLD");
    // 2026-11-25: tuf-b550 read 101-105 C at 0.5-0.85x cores and powered off at 110 C
    assert_eq!(
        vs("12", "110", 60.0, false, ""),
        "HOLD tctl 110 C >= 100 C critical"
    );
    let w = |l: &str, t: &str, held: bool| v(l, t, 60.0, held);
    assert_eq!(
        [
            w("12", "100", false),
            w("12", "99.9", false),
            w("12", "96", false),
            w("38.4", "96", false),
            w("12", "-", false)
        ],
        ["HOLD", "OK", "OK", "HOLD", "OK"]
    );
    let hot = Marks {
        crit: "111".into(),
        ..marks()
    };
    assert!(verdict("12", 24.0, "110", 60.0, false, "", &hot).starts_with("OK"));
    // a held machine clears only back under the throttle point, so 99.9 C does not flap
    assert_eq!(
        vs("12", "99.9", 60.0, true, ""),
        "HOLD held, tctl 99.9 C not yet under 95 C"
    );
    assert_eq!(
        [
            w("12", "95", true),
            w("12", "94.9", true),
            w("12", "-", true)
        ],
        ["HOLD", "CLEAR", "CLEAR"]
    );
}

#[test]
fn marks_from_env() {
    let s = Script::new();
    s.env("FLEET_HOLD_LOAD_X", "1000");
    let m = Marks::from_env("95", "100");
    assert_eq!(
        (m.hold_x.as_str(), m.clear_x.as_str(), m.crit.as_str()),
        ("1000", "1", "100")
    );
}

#[test]
fn thermal_pages() {
    let p = |l: &str, t: &str| thermal_page(l, 24.0, t, &marks(), "tuf-b550");
    assert_eq!(p("1", "105"), "page: urgent\nreason: tuf-b550 CPU at 105 C, at or over the 100 C critical mark (near its thermal shutdown)");
    assert_eq!(
        (p("1", "99.9"), p("1", "-")),
        ("page: low".into(), "page: low".into())
    );
    assert_eq!(
        p("72", "-"),
        "page: urgent\nreason: 5-min load 3.0x cores, past the 3x extreme mark"
    );
    assert_eq!(p("71.9", "-"), "page: low");
}

#[test]
fn runs_say_what_they_are() {
    let ps = "101 60 Unity /opt/Unity -batchmode -projectPath /wt/a -testPlatform PlayMode -logFile x
102 70 Unity /opt/Unity -batchmode -projectPath /wt/b -executeMethod Playground.EditorTools.HoldShots.ItemCli -quit
103 80 Unity /opt/Unity -batchmode -projectPath /wt/c -executeMethod Playground.PlaygroundBuild.BuildWindows -quit
104 90 Unity /opt/Unity -batchmode -projectPath /wt/d -quit
105 95 Unity /opt/Unity -batchMode -name AssetImportWorker1 -projectPath /wt/e -logFile x";
    let got: Vec<String> = parse_runs(ps)
        .iter()
        .map(|r| format!("{} {} {} {}", r.secs, r.proj, r.what, r.pid))
        .collect();
    assert_eq!(
        got,
        [
            "60 /wt/a PlayMode 101",
            "70 /wt/b HoldShots.ItemCli 102",
            "80 /wt/c PlaygroundBuild.BuildWindows 103",
            "90 /wt/d editor 104"
        ]
    );
}

#[test]
fn pane_from_tmux_env() {
    let env = tmux_env(b"A=1\0TMUX=/tmp/tmux-1000/lab,123,0\0TMUX_PANE=%8\0");
    assert_eq!(pane_of(env.as_ref()), "lab/%8");
    assert_eq!(pane_of(tmux_env(b"A=1\0").as_ref()), "-");
}

/// One process under a fake /proc: stat, comm and, when given, its cgroup.
fn fake_proc(proc: &Path, pid: u32, ppid: u32, comm: &str, cg: Option<&str>) {
    let d = proc.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("stat"), format!("{pid} ({comm}) S {ppid} 1 1\n")).unwrap();
    std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
    if let Some(c) = cg {
        std::fs::write(d.join("cgroup"), format!("0::{c}\n")).unwrap();
    }
}

/// Each `(pid, ppid, comm, cgroup)` under a fake /proc, no cgroup file for an empty one.
fn fake_procs(p: &Path, rows: &[(u32, u32, &str, &str)]) {
    for (pid, ppid, comm, cg) in rows {
        fake_proc(p, *pid, *ppid, comm, (!cg.is_empty()).then_some(*cg));
    }
}

#[test]
fn classify_user_units() {
    let p = scratch("classify-units");
    let u = "/user.slice/user-1000.slice/user@1000.service";
    let (svc, spawn) = (
        format!("{u}/app.slice/fleet-state.service"),
        format!("{u}/session.slice/tmux-spawn-1.scope"),
    );
    let lane = format!("{u}/app.slice/agentctl@fleet-dispatch.service");
    let c = |pid: &str| classify(&p, pid);
    fake_procs(
        &p,
        &[
            (30, 1, "systemd", ""),
            (40, 30, "fleet-sessions", svc.as_str()),
            (50, 40, "agent-panel", svc.as_str()),
        ],
    );
    assert_eq!(c("50"), ["unit", "fleet-state.service", "-"]); // ar-916: a service process is a unit
    fake_procs(
        &p,
        &[
            (60, 30, "make", spawn.as_str()),
            (70, 30, "bash", lane.as_str()),
            (80, 30, "make", ""),
        ],
    );
    assert_eq!(
        (c("60")[0].as_str(), c("70")[0].as_str()),
        ("orphan", "agentctl")
    );
    let hybrid = format!(
        "1:name=systemd:{u}/app.slice/other.service\n0::{u}/session.slice/tmux-spawn-2.scope\n"
    );
    std::fs::write(p.join("80/cgroup"), hybrid).unwrap();
    assert_eq!(c("80")[0], "orphan");
    std::fs::remove_dir_all(&p).unwrap();
}

#[test]
fn classify_ci_by_runner_slice() {
    // ar-1652, ar-111: a CI pool job or runner under ci.slice is ci, by runner slice
    let p = scratch("classify-ci");
    let c = |pid: &str| classify(&p, pid);
    let pool = "/ci.slice/ci-unity.slice/ci-unity-2.slice/docker-f303.scope";
    let runner =
        "/ci.slice/ci-unity.slice/ci-unity-1.slice/actions.runner.host-unity-pool-1.service";
    fake_procs(
        &p,
        &[
            (90, 1, "containerd-shim", pool),
            (91, 90, "Unity", pool),
            (95, 1, "dockerd-job", "/ci.slice/docker-10f3.scope"),
        ],
    );
    fake_procs(
        &p,
        &[
            (96, 1, "Runner.Listener", runner),
            (99, 1, "Unity", "/system.slice/docker-abcd.scope"),
        ],
    );
    assert_eq!(c("91"), ["ci", "ci-unity-2.slice", "-"]);
    assert_eq!(c("95"), ["ci", "ci.slice", "-"]);
    assert_eq!(c("96"), ["ci", "ci-unity-1.slice", "-"]);
    assert_eq!(c("99")[0], "orphan");
    std::fs::remove_dir_all(&p).unwrap();
}

/// `(pid, cpu, tree)` of each picked row.
fn picked(ps: &str) -> Vec<(String, String, String)> {
    pick(ps, 50.0, "systemd init tmux: kthreadd")
        .into_iter()
        .map(|Pick(t, p, _, c, _)| (p, c, t))
        .collect()
}

fn row(p: &str, c: &str, t: &str) -> (String, String, String) {
    (p.into(), c.into(), t.into())
}

#[test]
fn rows_pick_the_lowest_heavy_process() {
    // ar-231: a runner whose children each sit under the line shows with its subtree CPU
    let make = "1 0 0 0.0 systemd systemd\n10 1 0 1.0 make make -j\n11 10 0 20.0 cc1 cc1 a.c\n12 10 0 20.0 cc1 cc1 b.c\n13 10 0 20.0 cc1 cc1 c.c\n99 1 0 3.0 bash bash";
    assert_eq!(picked(make), [row("10", "1.0", "61.0")]);
    // a heavy child shows, its parent does not repeat it
    assert_eq!(
        picked(
            "20 1 0 2.0 node node run\n21 20 0 80.0 node node worker\n22 20 0 5.0 node node idle"
        ),
        [row("21", "80.0", "80.0")]
    );
    assert_eq!(
        picked("30 1 0 60.0 cc1 cc1 big\n31 30 0 10.0 as as x"),
        [row("30", "60.0", "70.0")]
    );
    // load scattered under init, systemd and tmux puts no row on the common ancestor
    let tmux = "1 0 0 0.0 systemd systemd\n2 1 0 0.0 systemd systemd --user\n3 2 0 0.0 tmux: tmux: server\n40 3 0 20.0 bash bash\n41 3 0 20.0 bash bash\n42 3 0 20.0 bash bash";
    assert!(picked(tmux).is_empty());
    let deep = "50 1 0 0.0 claude claude\n51 50 0 0.0 bash bash\n52 51 0 1.0 make make\n53 52 0 30.0 cc1 cc1 a\n54 52 0 30.0 cc1 cc1 b\n60 1 0 0.5 Unity Unity -batchmode -projectPath /p";
    assert_eq!(
        picked(deep),
        [row("52", "1.0", "61.0"), row("60", "0.5", "0.5")]
    );
}

#[test]
fn blocked_threads() {
    // the 2026-10-29 walk gets a row; short D and kernel threads do not
    let walk = "3546209 3546207 2331 S<l\n3546209 3546207 2331 D<l\n3546209 3546207 2331 D<l\n3546209 3546207 2331 D<l\n4100000 4099999 10 D\n2158286 2 50000 D\n2 0 50000 S\n900 1 50000 R";
    assert_eq!(
        blocked_pick(walk, 300.0),
        [("3546209".to_string(), 3, "2331".to_string())]
    );
    let most = blocked_pick("10 1 600 D\n20 1 600 D\n20 1 600 D\n30 1 299 D", 300.0);
    assert_eq!(
        most,
        [
            ("20".to_string(), 2, "600".to_string()),
            ("10".to_string(), 1, "600".to_string())
        ]
    );
    assert_eq!(d_threads("10 1 1 D\n10 1 1 D+\n11 2 9 D\n12 1 9 S"), 2);
}

/// The seat dir (seats 1-3 and queue.lock) and a lock table from the files' own ids: seats 1 and 3
/// held, a waiter on seat 2, seat 2's inode on another device, and two on queue.lock, no seat.
fn slot_fixture(d: &Path) -> Gate {
    let slots = d.join("slots");
    std::fs::create_dir_all(&slots).unwrap();
    let id = |n: &str| {
        use std::os::unix::fs::MetadataExt;
        let p = slots.join(format!("{n}.lock"));
        std::fs::write(&p, "").unwrap();
        let m = std::fs::metadata(&p).unwrap();
        let dev = m.dev();
        let (maj, min) = (
            ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff),
            (dev & 0xff) | ((dev >> 12) & !0xff),
        );
        (format!("{maj:02x}:{min:02x}:{}", m.ino()), m.ino())
    };
    let ((s1, _), (s2, i2), (s3, _), (q, _)) = (id("1"), id("2"), id("3"), id("queue"));
    let locks = format!("1: FLOCK  ADVISORY  WRITE 11 {s1} 0 EOF\n2: FLOCK  ADVISORY  WRITE 12 {s3} 0 EOF\n3: FLOCK  ADVISORY  WRITE 13 {q} 0 EOF\n3: -> FLOCK  ADVISORY  WRITE 14 {q} 0 EOF\n4: -> FLOCK  ADVISORY  WRITE 15 {s2} 0 EOF\n5: FLOCK  ADVISORY  READ 16 ff:ff:{i2} 0 EOF\n");
    std::fs::write(d.join("locks"), locks).unwrap();
    // the editors' parents: 101 under seat 1's holder (11), 102 under seat 3's (12) two up, 103 under a shell
    let proc = d.join("proc");
    [(101, 11), (102, 50), (50, 12), (103, 900), (900, 1)]
        .into_iter()
        .for_each(|(pid, ppid)| fake_proc(&proc, pid, ppid, "x", None));
    Gate {
        slot_dir: slots,
        locks: d.join("locks"),
        ledger: d.join("runs.tsv"),
        worktrees: d.join("worktrees"),
        proc,
        hosts: Hosts(String::new()),
    }
}

fn run(secs: &str, proj: &str, what: &str, pid: &str) -> super::gate::Run {
    super::gate::Run {
        secs: secs.into(),
        proj: proj.into(),
        what: what.into(),
        pid: pid.into(),
    }
}

#[test]
fn seats_and_editors_outside() {
    let d = scratch("seats");
    let g = slot_fixture(&d);
    let (seats, busy, queued, holders) = g.seat_counts().unwrap();
    assert_eq!((seats, busy, queued, holders.as_str()), (3, 2, 1, "11,12"));
    let runs = [
        run("2160", "p", "PlayMode", "101"),
        run("30", "p", "PlayMode", "102"),
        run("600", "p", "build", "103"),
    ];
    assert_eq!(g.unslotted(&runs, &holders), 1);
    assert_eq!(g.unslotted(&runs[..2], &holders), 0);
    std::fs::write(&g.locks, "").unwrap();
    assert_eq!(g.seat_counts().map(|c| (c.0, c.1, c.2)), Some((3, 0, 0)));
    (1..=3).for_each(|n| std::fs::remove_file(g.slot_dir.join(format!("{n}.lock"))).unwrap());
    assert!(g.seat_counts().is_none() && g.line().is_none());
    std::fs::remove_dir_all(&g.slot_dir).unwrap(); // no slots dir: no line, never a guessed outside count
    assert!(g.line().is_none());
    std::fs::remove_dir_all(&d).unwrap();
}

/// The run ledger: wt-a on feat/a (unmerged) with 5 fails in the last 2h, wt-b on feat/b
/// (squash-merged into origin/main) with 5 passes, wt-c with 4, a 3h-old pass and a killed run.
fn gate_ledger(d: &Path, g: &Gate) {
    let (up, t) = (d.join("up"), now());
    std::fs::create_dir_all(&up).unwrap();
    shs(
        &up,
        &[
            &["init", "-q", "-b", "main"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
        ],
    );
    for (wt, br, f) in [("wt-a", "feat/a", "g"), ("wt-b", "feat/b", "f")] {
        let w = g.worktrees.join(wt);
        sh(
            d,
            &["clone", "-q", up.to_str().unwrap(), w.to_str().unwrap()],
        );
        sh(&w, &["checkout", "-q", "-b", br]);
        std::fs::write(w.join(f), "work\n").unwrap();
        shs(&w, &[&["add", f], &["commit", "-q", "-m", "wip"]]);
    }
    std::fs::write(up.join("f"), "work\n").unwrap();
    shs(
        &up,
        &[&["add", "f"], &["commit", "-q", "-m", "squash b (#1)"]],
    );
    sh(&g.worktrees.join("wt-b"), &["fetch", "-q", "origin"]);
    let mut l = String::new();
    let mut add = |end: i64, res: &str, wt: &str, br: &str| {
        l += &format!("{end}\t{}\t{res}\tPlayMode\t{wt}\t{br}\tr\n", end - 60)
    };
    for i in 1..=5 {
        add(t - 100 * i, "fail", "wt-a", "feat/a");
        add(t - 100 * i, "pass", "wt-b", "feat/b");
    }
    (1..=4).for_each(|i| add(t - 50 * i, "pass", "wt-c", "feat/c"));
    add(t - 10800, "pass", "wt-c", "feat/c");
    add(t - 20, "killed", "wt-c", "feat/c");
    std::fs::write(&g.ledger, l).unwrap();
}

#[test]
fn gate_line_names_unmerged_repeats() {
    let d = scratch("gate");
    let g = slot_fixture(&d);
    let line = |g: &Gate| g.line_of(3, 2, 1, 0).unwrap();
    assert_eq!(
        line(&g),
        "gate: 2/3 seats busy, 1 queued, 2h: 0 fail, 0 pass"
    );
    assert_eq!(
        g.line_of(3, 2, 1, 1).unwrap(),
        "gate: 2/3 seats busy, 1 queued, 1 outside a seat, 2h: 0 fail, 0 pass"
    );
    gate_ledger(&d, &g);
    assert_eq!(line(&g), "gate: 2/3 seats busy, 1 queued, 2h: 5 fail, 9 pass, 1 killed; 5+ runs, not merged: feat/a x5");
    // a branch the worktree no longer has is not named, a conflicting one is
    let a = g.worktrees.join("wt-a");
    shs(
        &a,
        &[
            &["checkout", "-q", "-b", "other"],
            &["branch", "-q", "-D", "feat/a"],
        ],
    );
    assert!(!line(&g).contains("not merged"));
    sh(&a, &["checkout", "-q", "-b", "feat/a"]);
    std::fs::write(a.join("f"), "mine\n").unwrap();
    shs(
        &a,
        &[
            &["add", "f"],
            &["commit", "-q", "-m", "clash"],
            &["fetch", "-q", "origin"],
            &["update-ref", "refs/remotes/origin/main", "FETCH_HEAD"],
        ],
    );
    assert!(line(&g).ends_with("not merged: feat/a x5"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn gate_line_proves_on_forgejo_and_a_reaped_worktree() {
    let d = scratch("gate-forgejo");
    let g = slot_fixture(&d);
    let line = |g: &Gate| g.line_of(3, 2, 1, 0).unwrap();
    gate_ledger(&d, &g);
    // a Forgejo-canonical worktree proves on its forgejo remote, not a lagging GitHub origin
    let b = g.worktrees.join("wt-b");
    let base = agent_core::forge::remote::git(b.to_str().unwrap(), &["rev-parse", "origin/main~1"])
        .unwrap();
    let (forgejo, github) = (
        [
            "remote",
            "set-url",
            "forgejo",
            "https://git.example.test/o/r.git",
        ],
        ["remote", "add", "origin", "https://github.com/o/r.git"],
    );
    shs(
        &b,
        &[
            &["remote", "rename", "origin", "forgejo"],
            &forgejo,
            &github,
            &["update-ref", "refs/remotes/origin/main", &base],
        ],
    );
    std::fs::create_dir_all(b.join(".forgejo/workflows")).unwrap();
    std::fs::write(b.join(".forgejo/workflows/mirror-to-github.yaml"), "").unwrap();
    let fj = Gate {
        hosts: Hosts("git.example.test".into()),
        ..slot_fixture(&d)
    };
    assert!(line(&fj).ends_with("not merged: feat/a x5") && !line(&fj).contains("feat/b"));
    std::fs::remove_file(b.join(".forgejo/workflows/mirror-to-github.yaml")).unwrap();
    assert!(line(&g).contains("feat/b x5"));
    // a reaped worktree reads merged
    std::fs::remove_dir_all(g.worktrees.join("wt-a")).unwrap();
    assert!(!line(&g).contains("feat/a"));
    std::fs::remove_dir_all(&d).unwrap();
}

/// A textfile body with these gates, Tctl and run units, and an empty ledger.
fn facts(gates: Vec<String>, tctl: &str, units: Option<(String, Option<String>)>) -> Facts {
    let finished = super::gate::LEDGER_RESULTS
        .iter()
        .map(|r| (r.to_string(), 0))
        .collect();
    Facts {
        gates,
        tctl: tctl.into(),
        crit: "100".into(),
        units,
        finished,
        hours: (vec![], vec![]),
    }
}

#[test]
fn textfile_gate_lines() {
    let d = scratch("textfile");
    let proj = d.join("wt/unity-core-playground-agent-7");
    std::fs::create_dir_all(&proj).unwrap();
    sh(&proj, &["init", "-q", "-b", "feat/dodge-feel"]);
    let p = proj.to_str().unwrap();
    let nogit = d.join("nogit").display().to_string();
    let runs = [
        run("2160", p, "PlayMode", "101"),
        run("30", p, "PlayMode", "102"),
        run("600", &nogit, "build", "103"),
    ];
    let sess = |pid: &str| {
        if pid == "103" {
            "odd \"name\"".to_string()
        } else {
            "agent-7".into()
        }
    };
    // one gate per session/worktree/branch/platform, the older run's age wins; no branch reads -, quotes escaped
    assert_eq!(
        gate_lines(&runs, sess),
        [
            r#"fleet_local_gate{session="agent-7",worktree="unity-core-playground-agent-7",branch="feat/dodge-feel",platform="PlayMode",repo="-"} 2160"#,
            r#"fleet_local_gate{session="odd \"name\"",worktree="nogit",branch="-",platform="build",repo="-"} 600"#,
        ]
    );
    sh(
        &proj,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/Org/unity-core-playground.git",
        ],
    );
    assert!(gate_lines(&runs[..1], sess)[0].ends_with(r#"repo="unity-core-playground"} 2160"#));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn textfile_body() {
    // the body: no gates still publishes the families; the session count is hub-core's; no sensor, no series
    let b = body(&facts(vec![], "-", None));
    assert!(
        b.contains("# TYPE fleet_local_gate_finished gauge\n")
            && b.contains("fleet_local_gate_finished{result=\"pass\"} 0\n")
    );
    assert!(
        b.contains("# TYPE fleet_local_gate_by_hour gauge\n")
            && !b.contains("fleet_local_gate{")
            && !b.contains("fleet_local_gate_by_hour{")
    );
    [
        "fleet_agent_sessions",
        "fleet_cpu_tctl_celsius",
        "fleet_run_units",
        "fleet_local_slots",
        "fleet_local_unslotted",
    ]
    .into_iter()
    .for_each(|gone| assert!(!b.contains(gone), "{gone}"));
    let b = body(&facts(
        vec!["g 1".into()],
        "101.2",
        Some(("14".into(), Some("5".into()))),
    ));
    assert!(b.contains("\ng 1\n") && b.contains("\nfleet_cpu_tctl_celsius 101.2\n"));
    assert!(b.contains("\nfleet_run_units 14\n") && b.contains("\nfleet_run_units_max 5\n"));
    assert!(!body(&facts(vec![], "-", Some(("14".into(), None)))).contains("fleet_run_units_max"));
}

#[test]
fn textfile_write() {
    let d = scratch("textfile-write");
    // readable by node_exporter's user, no temp left; a missing directory fails and writes nothing
    let out = d.join("out");
    std::fs::create_dir_all(&out).unwrap();
    assert_eq!(write(&out, "x\n"), 0);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(out.join("fleet_local.prom"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
    assert_eq!(write(&d.join("absent"), "x\n"), 1);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn textfile_run_units() {
    let d = scratch("units");
    let hr = d.join("headroom.json");
    let put = |doc: &str| std::fs::write(&hr, doc).unwrap();
    let ru =
        |n: usize, holder: bool, host: &str, roster: bool| run_units(n, &hr, holder, host, roster);
    let u = |a: &str, b: Option<&str>| Some((a.to_string(), b.map(String::from)));
    // no reading is no series, a worker's units are its sessions even then
    assert_eq!(ru(14, false, "workstation", false), None);
    put(r#"{"live_runs": 7, "units_max": 23, "hosts": {"razer-laptop": 5}}"#);
    assert_eq!(ru(14, false, "razer-laptop", true), u("14", Some("5")));
    assert_eq!(ru(0, false, "razer-laptop", true), u("0", Some("5")));
    // the lease holder, and a dispatching machine off the roster, publish the pass's numbers
    assert_eq!(ru(14, true, "razer-laptop", true), u("7", Some("23")));
    assert_eq!(ru(14, false, "workstation", false), u("7", Some("23")));
    put(r#"{"live_runs": 7, "units_max": 23, "hosts": {}}"#);
    assert_eq!(ru(14, false, "razer-laptop", true), u("14", None));
    // a stale pass: the worker publishes its units and no size, the holder nothing
    put(r#"{"live_runs": 7, "units_max": 23, "hosts": {"razer-laptop": 5}}"#);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    std::fs::File::options()
        .write(true)
        .open(&hr)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(ru(14, false, "razer-laptop", true), u("14", None));
    assert_eq!(ru(14, false, "workstation", false), None);
    // a document without the two numbers, or corrupt, is no series, never null
    for doc in [
        r#"{"error": "agent-queue unreadable"}"#,
        r#"{"live_runs": null, "units_max": 23}"#,
        r#"{"live_runs": 7"#,
    ] {
        put(doc);
        assert_eq!(ru(14, false, "workstation", false), None, "{doc}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn textfile_ledger_day() {
    let d = scratch("ledger");
    let g = Gate {
        ledger: d.join("runs.tsv"),
        ..slot_fixture(&d)
    };
    let (t, ended) = (now(), now() - 7200);
    let hour = ended / 3600 * 3600;
    let rows: [(i64, &str, &str, &str); 9] = [
        (t - 100, "pass", "PlayMode", "b"),
        (t - 50, "fail", "PlayMode", "b"),
        (t - 90000, "pass", "PlayMode", "b"),
        (t - 10, "bogus", "PlayMode", "b"),
        (t - 100, "killed", "PlayMode", "b"),
        (t - 50, "flood", "PlayMode", "b"),
        (ended, "fail", "PlayMode", "feat/x"),
        (ended, "killed", "EditMode", "feat/\"y\""),
        (ended, "pass", "PlayMode", "feat/x"),
    ];
    let text: String = rows
        .iter()
        .map(|(e, r, p, b)| format!("{e}\t{e}\t{r}\t{p}\twt\t{b}\tgame\n"))
        .collect();
    std::fs::write(&g.ledger, text).unwrap();
    let st = g.stats(super::gate::LEDGER_WINDOW_SECS);
    let n = |r: &str| st.iter().find(|s| s.0 == r).unwrap().1;
    assert_eq!(
        [n("pass"), n("fail"), n("timeout"), n("killed"), n("flood")],
        [2, 2, 0, 2, 1]
    );
    let (by, failed) = g.hours();
    assert!(by.contains(&format!(
        "fleet_local_gate_by_hour{{hour=\"{hour}\",result=\"pass\"}} 1"
    )));
    assert_eq!(
        failed
            .iter()
            .filter(|l| l.contains(&format!("hour=\"{hour}\"")))
            .count(),
        2
    );
    assert!(failed.contains(&format!("fleet_local_gate_failed{{hour=\"{hour}\",repo=\"game\",branch=\"feat/x\",platform=\"PlayMode\",result=\"fail\"}} 1")));
    assert!(failed.contains(&format!("fleet_local_gate_failed{{hour=\"{hour}\",repo=\"game\",branch=\"feat/\\\"y\\\"\",platform=\"EditMode\",result=\"killed\"}} 1")));
    std::fs::remove_file(&g.ledger).unwrap();
    assert_eq!((g.hours(), g.stats(86400)[0].1), ((vec![], vec![]), 0));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn textfile_ledger_counts_the_hour_ended() {
    let d = scratch("hours");
    let g = Gate {
        ledger: d.join("runs.tsv"),
        ..slot_fixture(&d)
    };
    let (t, e) = (now(), now() - 7200);
    let hour = e / 3600 * 3600;
    let text = format!("{e}\t{}\tpass\tP\twt\tb\tr\n{e}\t{}\tpass\tP\twt\tb\tr\n{e}\t{}\tfail\tP\twt\tb\tr\n{}\t{}\tpass\tP\twt\tb\tr\n{e}\t{e}\tbogus\tP\twt\tb\tr\n", e - 20000, e - 60, e - 60, t - 90000, t - 90600);
    std::fs::write(&g.ledger, text).unwrap();
    let pass = format!("fleet_local_gate_by_hour{{hour=\"{hour}\",result=\"pass\"}} 2");
    assert_eq!(
        g.hours().0,
        [
            format!("fleet_local_gate_by_hour{{hour=\"{hour}\",result=\"fail\"}} 1"),
            pass
        ]
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// A Script whose gh answers rate_limit with core `rem` and `reset`, and the workflows probe with
/// `wf` when given (else it fails), at clock `t`, with the calls in `dir`.
fn gh_script(t: i64, dir: &Path, rem: i64, reset: i64, wf: Option<(i64, i64)>) -> Script {
    let s = Script::new();
    s.clock(t)
        .env("GH_CALLS_DIR", dir.to_str().unwrap())
        .env("FLEET_GH_PROBE_TTL_S", "0");
    s.ok("rate_limit", &format!("{rem} 5000 {reset}"));
    match wf {
        Some((r, at)) => s.ok("actions/workflows", &format!("HTTP/2.0 200 OK\r\nX-Ratelimit-Remaining: {r}\r\nX-Ratelimit-Reset: {at}\r\n\r\n{{}}\n")),
        None => s.on("actions/workflows", 1, "", ""),
    };
    s
}

#[test]
fn gh_budget_line() {
    let (t, d) = (2_000_000_000, scratch("ghb"));
    let calls = format!("{t}\tuser\t0\tci-gate.sh\t-\trun\n").repeat(3);
    std::fs::write(d.join(format!("{}.tsv", local_day(t))), calls).unwrap();
    let line = |rem: i64, reset: i64, wf: Option<(i64, i64)>| {
        let _s = gh_script(t, &d, rem, reset, wf);
        budget()
    };
    assert_eq!(
        line(4200, t + 3000, Some((4500, t + 2000))),
        format!(
            "github: 4200/5000 REST calls left, resets {}",
            local_clock(t + 3000)
        )
    );
    assert!(line(300, t + 3000, Some((4500, t + 2000)))
        .ends_with(", LOW; last 10 min on the user token: ci-gate.sh x3"));
    assert!(!line(300, t + 300, Some((4500, t + 2000))).contains("LOW")); // the reset is minutes away
                                                                          // 2026-10-29: rate_limit read 2,964 left while every actions/workflows call was refused
    let want = format!("github: 0/5000 REST calls left (actions/workflows), resets {}, LOW; last 10 min on the user token: ci-gate.sh x3", local_clock(t + 2000));
    assert_eq!(line(2964, t + 3000, Some((0, t + 2000))), want);
    assert_eq!(
        line(2964, t + 3000, None),
        format!(
            "github: 2964/5000 REST calls left, resets {}",
            local_clock(t + 3000)
        )
    );
    let s = Script::new();
    s.on("gh", 1, "", "");
    assert_eq!(budget(), "github: rate limit unreadable");
    drop(s);
    let s = gh_script(t, &d, 100, t + 3000, None);
    s.env("GH_BUDGET_RESERVE", "x");
    assert!(budget().ends_with(", GH_BUDGET_RESERVE not a number so never LOW"));
    drop(s);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn gh_callers_in_the_window() {
    let (t, d) = (2_000_000_000, scratch("ghc"));
    let row = |at: i64, who: &str, c: &str| format!("{at}\t{who}\t0\t{c}\t-\trun\n");
    let text = [
        row(t - 900, "user", "zsh"),
        row(t, "user", "zsh"),
        row(t, "user", "agent-land").repeat(3),
        row(t, "user:app-error", "agent-land"),
        row(t, "app:acme", "gh-run-wait").repeat(5),
    ]
    .concat();
    let f = d.join(format!("{}.tsv", local_day(t)));
    std::fs::write(&f, text).unwrap();
    let s = Script::new();
    s.clock(t);
    assert_eq!(callers(&d), "agent-land x4, zsh x1");
    std::fs::remove_file(&f).unwrap();
    assert_eq!(callers(&d), "");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn gh_callers_report_by_caller_and_grant() {
    let (t, d) = (2_000_000_000, scratch("ghr"));
    let r6 = |w: &str, c: &str| format!("{t}\t{w}\t0\t{c}\t-\trun\n");
    let r7 = |at: i64, w: &str, c: &str, g: &str| format!("{at}\t{w}\t0\t{c}\t-\trun\t{g}\n");
    std::fs::write(
        d.join("2026-11-24.tsv"),
        [
            r6("user", "zsh"),
            r6("user:deferred", "red-causes.py").repeat(2),
            r6("user:deferred", "zsh"),
        ]
        .concat(),
    )
    .unwrap();
    let new = [
        r7(t, "user", "bash", "-"),
        r7(t, "user", "bash", "agent-land"),
        r7(t, "user", "timeout", "agent-land"),
        r7(t, "user", "bash", "ci-gate.sh"),
        r7(t, "user:deferred", "red-causes.py", "-"),
        r7(t, "app:acme", "bash", "-"),
        r7(t - 5000, "user", "zsh", "-"),
    ];
    std::fs::write(d.join("2026-11-25.tsv"), new.concat()).unwrap();
    let want = "user:deferred (waited for the reset): 4\n  3\tred-causes.py\n  1\tzsh\nreserve-granted reads: 3 (granting ancestor via parent)\n  1\tci-gate.sh via bash\n  1\tagent-land via timeout\n  1\tagent-land via bash\nuser rows without the granting column (logged before the column, ar-3009): 4\n";
    assert_eq!(callers_report(&d, t - 100), want);
    std::fs::remove_dir_all(&d).unwrap();
    assert_eq!(
        callers_report(&d, 0),
        format!("no gh call log in {}\n", d.display())
    );
}

#[test]
fn gh_workflow_bucket_is_cached_for_its_ttl() {
    let (t, d) = (2_000_000_000, scratch("ghw"));
    let s = gh_script(t, &d, 4200, t + 3000, Some((3000, t + 2000)));
    s.env("FLEET_GH_PROBE_TTL_S", "300")
        .env("FLEET_GH_PROBE_REPO", "o/r");
    (0..3).for_each(|_| assert_eq!(wf_bucket(&d), Some((3000, t + 2000))));
    assert_eq!(s.count("actions/workflows"), 1);
    let f = d.join("actions-budget");
    // older than the TTL, a reset passed, another repo's, a corrupt line: each read again
    let stale = [
        format!("o/r {} 3000 {}", t - 301, t + 2000),
        format!("o/r {t} 3000 {}", t - 1),
        format!("other/repo {t} 3000 {}", t + 2000),
        format!("o/r abc 3000 {}", t + 2000),
    ];
    for (i, line) in stale.iter().enumerate() {
        std::fs::write(&f, format!("{line}\n")).unwrap();
        assert_eq!(wf_bucket(&d).map(|b| b.0), Some(3000));
        assert_eq!(s.count("actions/workflows"), i + 2, "{line}");
    }
    wf_bucket(&d);
    assert_eq!(s.count("actions/workflows"), 5);
    std::fs::remove_dir_all(&d).unwrap();
}

fn busy(rows: &[(&str, &str)], ci: &[&str]) -> (String, bool) {
    let rows: Vec<(String, String)> = rows
        .iter()
        .map(|(h, r)| (h.to_string(), r.to_string()))
        .collect();
    busy_line(&rows, &ci.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

#[test]
fn busy_lines() {
    let four = [
        ("workstation", "0.54"),
        ("ms-a2", "0.38"),
        ("razer-laptop", "0.07"),
        ("deskslim-2", "0.49"),
    ];
    assert_eq!(busy(&four, &[]), ("fleet: no host over 90% busy (4 hosts; busiest workstation 54%, deskslim-2 49%, ms-a2 38%)".into(), false));
    // the 2026-11-18 afternoon
    assert_eq!(
        busy(&[("workstation", "0.96"), ("ms-a2", "0.50")], &[]),
        (
            "fleet: OVER 90% busy: workstation (workstation 96%; of 2 hosts)".into(),
            true
        )
    );
    assert_eq!(
        busy(&[("workstation", "0.899")], &[]),
        (
            "fleet: no host over 90% busy (1 hosts; busiest workstation 89%)".into(),
            false
        )
    );
    // ar-8355: a CI-only host with its pool queued is counted, never judged
    let ci = busy(
        &[
            ("workstation", "0.54"),
            ("ms-a2", "0.97"),
            ("deskslim-2", "0.93"),
        ],
        &["ms-a2", "deskslim-2"],
    );
    assert_eq!(
        ci,
        (
            "fleet: no host over 90% busy (3 hosts, 2 CI-only left out; busiest workstation 54%)"
                .into(),
            false
        )
    );
    let over = busy(&[("workstation", "0.96"), ("ms-a2", "0.97")], &["ms-a2"]);
    assert_eq!(
        over,
        (
            "fleet: OVER 90% busy: workstation (workstation 96%; of 2 hosts, 1 CI-only left out)"
                .into(),
            true
        )
    );
    assert_eq!(
        busy(&[("ms-a2", "0.97")], &["ms-a2"]),
        (
            "fleet: no host over 90% busy (1 hosts, all CI-only, none judged)".into(),
            false
        )
    );
    let (none, bad) = busy(&[], &[]);
    assert!(none.contains("unreadable") && !bad);
}

#[test]
fn cap_lines() {
    let c = |n: &str, w: &str, p: &str| cap_line(n, w, p);
    let ok = |s: &str| (s.to_string(), false);
    let bad = |s: &str| (s.to_string(), true);
    // systemd's merged spelling equals the inventory's
    assert_eq!(
        c(
            "ws",
            "2-7,8-15,18-31",
            "tmux-spawn-a.scope 2-15 18-31\napp-agentctl.slice 2-15 18-31\ndropin 2-15,18-31"
        ),
        ok("cap: ws 2-7,8-15,18-31 live on 2 of 2 units")
    );
    assert_eq!(
        c(
            "ws",
            "2-15,18-31",
            "tmux-spawn-a.scope 2-14\ndropin 2-15,18-31"
        ),
        ok("cap: ws 2-15,18-31 live on 1 of 1 units")
    );
    // a unit on every CPU, or with no cpuset, is NOT live
    let razer = "tmux-spawn-a.scope 1-7 9-15\ntmux-spawn-b.scope 0-15\ntmux-spawn-c.scope \ndropin 1-7,9-15";
    assert_eq!(c("razer", "1-7,9-15", razer), bad("cap: razer NOT live: 2 of 3 units outside 1-7,9-15 (tmux-spawn-b.scope on 0-15, tmux-spawn-c.scope on no cpuset)"));
    // ar-7902: drop-ins on disk holding another set than agent_cpus are NOT deployed
    let w = "2-11,18-27";
    assert_eq!(c("ws", w, "tmux-spawn-a.scope 2-11 18-27\nagent-b.scope 2-15 18-31\ndropin 2-15,18-31"), bad("cap: ws NOT deployed: drop-ins hold 2-15,18-31, agent_cpus is 2-11,18-27 (1 of 2 units outside)"));
    assert_eq!(c("ws", w, "tmux-spawn-a.scope 2-11 18-27\ndropin 2-11,18-27 2-15,18-31"), bad("cap: ws NOT deployed: drop-ins hold 2-15,18-31, agent_cpus is 2-11,18-27 (0 of 1 units outside)"));
    let none = bad("cap: ws NOT deployed: no 50-agent-cpus.conf drop-in, agent_cpus is 2-11,18-27 (0 of 1 units outside)");
    assert_eq!(c("ws", w, "tmux-spawn-a.scope 2-11 18-27\ndropin "), none);
    assert_eq!(c("ws", w, "tmux-spawn-a.scope 2-11 18-27"), none);
    assert_eq!(
        c(
            "ws",
            "2-7,8-11,18-27",
            "tmux-spawn-a.scope 2-11 18-27\ndropin 2-11,18-27"
        ),
        ok("cap: ws 2-7,8-11,18-27 live on 1 of 1 units")
    );
    assert_eq!(
        c("ws", w, "tmux-spawn-a.scope 0-31\ndropin 2-11,18-27"),
        bad("cap: ws NOT live: 1 of 1 units outside 2-11,18-27 (tmux-spawn-a.scope on 0-31)")
    );
    assert_eq!(
        c("razer", "1-7,9-15", "dropin 1-7,9-15"),
        ok("cap: razer 1-7,9-15 set, no agent unit running")
    );
}

#[test]
fn cap_probe_reads_units_and_dropins() {
    let d = scratch("probe");
    let (u, bin) = (d.join("user"), d.join("bin"));
    for (dir, body) in [
        (
            "agent-.scope.d/50-agent-cpus.conf",
            "# managed\n[Scope]\nAllowedCPUs=2-11,18-27\n",
        ),
        (
            "tmux-spawn-.scope.d/50-agent-cpus.conf",
            "[Scope]\nAllowedCPUs=2-11,18-27\n",
        ),
        (
            "fleet-.service.d/50-agent-cpus.conf",
            "[Service]\nAllowedCPUs=2-15,18-31\n",
        ),
        (
            "other.d/50-AllowedCPUs.conf",
            "[Service]\nAllowedCPUs=0-31\n",
        ),
    ] {
        std::fs::create_dir_all(u.join(dir).parent().unwrap()).unwrap();
        std::fs::write(u.join(dir), body).unwrap();
    }
    std::fs::create_dir_all(&bin).unwrap();
    let stub = "#!/usr/bin/env bash\ncase \"$*\" in\n  *list-units*) printf 'tmux-spawn-a.scope loaded active running x\\nfleet-b.service loaded active running y\\n' ;;\n  *tmux-spawn-a.scope*EffectiveCPUs*) echo '2-11 18-27' ;;\n  *fleet-b.service*EffectiveCPUs*) echo '2-15 18-31' ;;\nesac\n";
    std::fs::write(bin.join("systemctl"), stub).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        bin.join("systemctl"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let probe = || {
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = crate::output(
            Command::new("bash")
                .args(["-c", &cap_probe()])
                .env("PATH", path),
        )
        .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let s = Script::new();
    s.real("bash -c"); // the probe runs for real against the fake systemctl on PATH
    s.env("FLEET_CAP_DROPIN_DIR", u.to_str().unwrap());
    let out = probe();
    assert_eq!(
        out,
        "tmux-spawn-a.scope 2-11 18-27\nfleet-b.service 2-15 18-31\ndropin 2-11,18-27 2-15,18-31\n"
    );
    assert_eq!(cap_line("ws", "2-11,18-27", &out).0, "cap: ws NOT deployed: drop-ins hold 2-15,18-31, agent_cpus is 2-11,18-27 (1 of 2 units outside)");
    std::fs::remove_dir_all(&u).unwrap();
    assert!(probe().ends_with("\ndropin \n"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn cap_probes_here_only_for_this_host() {
    // ar-7455: a host's local flag does not probe it here; only FLEET_HOST is
    let h = crate::json::parse(r#"{"name":"cachyos-x8664-main","dest":"u@ws","port":22,"agent_cpus":"2-11,18-27","local":true}"#).unwrap();
    let here = cap_argv(&h, "cachyos-x8664-main");
    assert_eq!(here[..2], ["bash", "-c"]);
    let there = cap_argv(&h, "razer-laptop");
    assert!(there[0] != "bash" && there.contains(&"u@ws".to_string()));
}

#[test]
fn fleet_lines_unanswered_host_is_unconfirmed() {
    let busy = [
        ("ws".to_string(), "0.4".to_string()),
        ("ms-a2".into(), "0.97".into()),
    ];
    let hosts: Vec<_> = [
        r#"{"name":"ws","dest":"ws","port":22,"agent_cpus":"2-15"}"#,
        r#"{"name":"lap","dest":"lap","port":22,"agent_cpus":"1-7"}"#,
    ]
    .iter()
    .map(|j| crate::json::parse(j).unwrap())
    .collect();
    let ci = ["ms-a2".to_string()];
    let (out, fail) = lines(&busy, &ci, &hosts, |h| {
        (h.at("name").text() == "ws").then(|| "tmux-spawn-a.scope 2-15\ndropin 2-15\n".to_string())
    });
    assert_eq!(
        out,
        [
            "fleet: no host over 90% busy (2 hosts, 1 CI-only left out; busiest ws 40%)",
            "cap: ws 2-15 live on 1 of 1 units",
            "cap: lap 1-7 unconfirmed (did not answer)"
        ]
    );
    assert!(!fail);
    let (out, fail) = lines(&busy, &ci, &hosts, |_| {
        Some("tmux-spawn-a.scope 0-15\ndropin 2-15\n".into())
    });
    assert!(fail && out[1].starts_with("cap: ws NOT live"));
}

#[test]
fn tctl_marks_are_cpu_temps() {
    let lib = include_str!("../../../../lib/cpu-temp.sh");
    assert!(
        lib.contains(&format!(": \"${{FLEET_HOT_TCTL:={HOT_TCTL}}}\""))
            && lib.contains(&format!(": \"${{FLEET_CRIT_TCTL:={CRIT_TCTL}}}\""))
    );
}

#[test]
fn tctl_reads_k10temp_first_else_the_hottest_zone() {
    let d = scratch("tctl");
    let put = |rel: &str, v: &str| {
        std::fs::create_dir_all(d.join(rel).parent().unwrap()).unwrap();
        std::fs::write(d.join(rel), v).unwrap();
    };
    let (h, t) = (
        d.join("hwmon").display().to_string(),
        d.join("thermal").display().to_string(),
    );
    assert_eq!(read_tctl(&h, &t), "-");
    put("thermal/thermal_zone0/temp", "-1\n");
    put("thermal/thermal_zone1/temp", "61500\n");
    put("thermal/thermal_zone2/temp", "48000\n");
    put("hwmon/hwmon0/name", "nvme\n");
    put("hwmon/hwmon0/temp1_input", "99000\n");
    assert_eq!(read_tctl(&h, &t), "61.5");
    put("hwmon/hwmon1/name", "k10temp\n");
    put("hwmon/hwmon1/temp1_input", "87260\n");
    assert_eq!(read_tctl(&h, &t), "87.3");
}
