//! Who may move the fleet lease: the real `fleet-lease pin`, and `fleet-node drill failover` asking the real
//! `agent-core settings agent-session`, as a caller AGENT_CALLER_FAKE names (ar-13589). The stores' remotes
//! are local bare repos, each machine a peer clone with its own FLEET_HOST, and FLEET_LEASE_NOW is the clock.
//! The rest of fleet-lease is tests/unit/fleet_lease.bats, of the drill tests/unit/fleet_failover_drill.bats.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use agent_core::exec_stub::write_exec;
use agent_core::git_fixture::git;
use agent_core::scratch::Scratch;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const T0: i64 = 1_800_000_000;
const HUMAN: &str = r#"{"kind":"human"}"#;
const UNKNOWN: &str = r#"{"kind":"unknown"}"#;
const AGENT: &str = r#"{"kind":"session","claude":true,"session":"s-1"}"#;

/// `built` as the program of a checkout, which fleet-node finds from its own path: a hard link, so the tree
/// is beside the build, in cargo's folder for a test's files. Its fleet-host-run reaches no machine.
fn in_checkout(built: &Path, tag: &str) -> PathBuf {
    let local = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("lease-{tag}/.local"));
    for dir in ["lib", "bin", "src/target/release"] {
        std::fs::create_dir_all(local.join(dir)).unwrap();
    }
    write_exec(&local.join("bin/fleet-host-run"), "#!/bin/sh\nexit 0\n");
    let exe = local.join("src/target/release/fleet-node");
    // One an earlier run linked is an older build.
    if exe.exists() {
        std::fs::remove_file(&exe).unwrap();
    }
    std::fs::hard_link(built, &exe).unwrap();
    exe
}

struct Fleet(Scratch);

impl Fleet {
    /// Machines a and b, neither holding the lease, and the real programs on PATH.
    fn new(tag: &str) -> Fleet {
        let f = Fleet(Scratch::new(&format!("kblab-lease-{tag}")));
        for name in ["agent-core", "fleet-lease", "fleet-node"] {
            let built = Path::new(env!("CARGO_BIN_EXE_kblab"))
                .with_file_name("examples")
                .join(name);
            assert!(
                built.exists(),
                "{} is not built: run cargo test with no --test, which builds the examples",
                built.display()
            );
            std::fs::create_dir_all(f.0.join("bin")).unwrap();
            let run = match name {
                "fleet-node" => in_checkout(&built, tag),
                _ => built,
            };
            symlink(run, f.0.join("bin").join(name)).unwrap();
        }
        for r in ["origin.git", "backup.git"] {
            git(&*f.0, &["init", "-q", "--bare", "-b", "master", r]);
        }
        f.write(
            "store.env",
            &format!(
                "STORE_PRIMARY_URL=\"{0}/origin.git\"\nSTORE_BACKUP_URL=\"{0}/backup.git\"\n",
                f.0.display()
            ),
        );
        f.write(
            "agents/fleet-dispatch.conf",
            "KIND=oneshot\nSCOPE=singleton\n",
        );
        f.write("agents/sentinel.conf", "KIND=persistent\nSCOPE=singleton\n");
        for m in ["a", "b"] {
            f.write(&format!("{m}/.sync/peer"), "joined\n");
        }
        // No unit of this machine is read or touched, no page is sent, and no other machine is reached.
        write_exec(
            &f.0.join("bin/systemctl"),
            &format!(
                "#!/bin/sh\necho \"$FLEET_HOST $*\" >> '{0}/systemctl.log'\nfor u; do :; done\ncase \"$2\" in is-active) [ -e \"{0}/active.$FLEET_HOST.$u\" ] ;; esac\n",
                f.0.display()
            ),
        );
        for stub in ["node-stub", "notify-stub", "bin/ssh"] {
            write_exec(&f.0.join(stub), "#!/bin/sh\nexit 0\n");
        }
        f
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap_or_default()
    }

    /// `host`'s lease-ready record in `store`, as `fleet-node publish` writes it.
    fn ready(&self, store: &str, host: &str, candidate: bool, ready: bool) {
        let needs = if ready {
            ""
        } else {
            "\"sign in account main\""
        };
        self.write(
            &format!("{store}/lease-ready/{host}"),
            &format!(r#"{{"host":"{host}","at":{T0},"candidate":{candidate},"ready":{ready},"needs":[{needs}]}}"#),
        );
    }

    /// `words` on machine `m` at `now`, run by `caller`, with nothing else of this process's environment.
    fn run(&self, caller: &str, m: &str, now: i64, words: &[&str]) -> Output {
        let path = std::env::var("PATH").unwrap();
        fleet_base::output(
            Command::new(self.path("bin").join(words[0]))
                .args(&words[1..])
                .env_clear()
                .env("PATH", format!("{}:{path}", self.path("bin").display()))
                .env("HOME", self.path("home"))
                .env("AGENT_CALLER_FAKE", caller)
                .env("AGENT_STORE_DIR", self.path(m))
                .env("FLEET_HOST", m)
                .env("FLEET_LEASE_NOW", now.to_string())
                .env("FLEET_LEASE_NODE", self.path("node-stub"))
                .env("FLEET_LEASE_NOTIFY", self.path("notify-stub"))
                .env("FLEET_LEASE_UNIT_DIR", self.path("units"))
                .env("FLEET_INVENTORY", self.path("inventory.yml"))
                .env("STORE_SYNC_CONF", self.path("store.env"))
                .env("STORE_SYNC_SSH_KEY", "/nonexistent")
                .env("AGENTCTL_CONF_DIR", self.path("agents"))
                .env("XDG_RUNTIME_DIR", self.path("run"))
                .env("DRILL_POLL_S", "0")
                .env("DRILL_LEASE_WAIT_S", "3")
                .env("DRILL_PASS_WAIT_S", "0")
                .env("SENTINEL_STATE", self.path(m).join("watch")),
        )
        .unwrap()
    }

    fn lease(&self, caller: &str, m: &str, now: i64, words: &[&str]) -> Output {
        self.run(caller, m, now, &[&["fleet-lease"], words].concat())
    }

    /// The holder each remote's lease branch names, origin first.
    fn holders(&self) -> [String; 2] {
        ["origin.git", "backup.git"].map(|r| {
            let lease = git(self.path(r), &["show", "lease/fleet:lease"]);
            let holder = lease.lines().find_map(|l| l.strip_prefix("holder="));
            holder.unwrap_or_default().to_string()
        })
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn said(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), err(o))
}

#[test]
fn only_the_human_pins_and_the_old_holder_then_stops() {
    let f = Fleet::new("pin");
    f.write("active.a.agentctl@sentinel.service", "");
    assert!(f.lease(AGENT, "a", T0, &["renew"]).status.success());
    assert_eq!(f.holders(), ["a", "a"]);
    f.ready("b", "b", true, true);
    for (caller, why) in [
        (UNKNOWN, "the process tree does not show who runs this"),
        (
            AGENT,
            "this is an agent session (CLAUDE_CODE_SESSION_ID=s-1)",
        ),
    ] {
        let out = f.lease(caller, "b", T0 + 10, &["pin", "b"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(err(&out).contains(why), "{out:?}");
        // The key the refusal names is a human-only one, so agent-ask post files the pin ask (ar-10100).
        assert!(err(&out).contains("capability: fleet-lease-pin"), "{out:?}");
        assert_eq!(f.holders(), ["a", "a"]);
    }
    let out = f.lease(HUMAN, "b", T0 + 20, &["pin", "b"]);
    assert!(out.status.success(), "{out:?}");
    assert!(said(&out).contains("fleet-lease: pinned the fleet lease to b (was a)"));
    // The roster has no machine a, so the pin's own renew there fails and says so.
    assert!(err(&out).contains("renew on a failed"), "{out:?}");
    assert_eq!(f.holders(), ["b", "b"]);
    let log = git(
        f.path("origin.git"),
        &["log", "--format=%s", "-3", "lease/fleet"],
    );
    assert!(log.contains("pinned by b"), "{log}");
    // a's own record still says a, its lease far from expiry: its renew reads origin and stops.
    let said_a = said(&f.lease(HUMAN, "a", T0 + 30, &["renew"]));
    for line in [
        "fleet-lease: origin names b as the holder of the fleet lease, so a stops its singletons",
        "fleet-lease: stopped agentctl@sentinel.service: a does not hold the fleet lease",
    ] {
        assert!(said_a.contains(line), "{said_a}");
    }
    let gate = f.lease(HUMAN, "a", T0 + 30, &["fleet-dispatch"]);
    assert_eq!(gate.status.code(), Some(1), "{gate:?}");
    assert!(f.lease(HUMAN, "b", T0 + 30, &["held"]).status.success());
}

#[test]
fn pin_refuses_a_host_that_cannot_hold_the_lease_and_warns_on_one_not_ready() {
    let f = Fleet::new("ready");
    f.lease(HUMAN, "a", T0, &["renew"]);
    let pin = |to| f.lease(HUMAN, "b", T0 + 10, &["pin", to]);
    let out = pin("bb");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        err(&out).contains("bb has no lease-ready record"),
        "{out:?}"
    );
    f.ready("b", "b", false, true);
    let out = pin("b");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(err(&out).contains("b never holds the lease"), "{out:?}");
    assert_eq!(f.holders(), ["a", "a"]);
    // NEGATIVE CONTROL: one that may hold it but is not ready pins, its first need said.
    f.ready("b", "b", true, false);
    let out = pin("b");
    assert!(out.status.success(), "{out:?}");
    let want = "b is not lease-ready (sign in account main); pinning anyway";
    assert!(err(&out).contains(want), "{out:?}");
    assert_eq!(f.holders(), ["b", "b"]);
}

/// The record is saved first, so a backup write that hangs leaves none stale (ar-11143). A pin to this
/// machine starts its tenure, and a re-pin to the holder keeps it.
#[test]
fn a_pin_saves_this_machines_record_before_backup_and_starts_its_tenure() {
    let f = Fleet::new("record");
    f.lease(HUMAN, "a", T0, &["renew"]);
    f.ready("b", "b", true, true);
    write_exec(
        &f.path("backup.git/hooks/pre-receive"),
        &format!(
            "#!/bin/sh\ncp '{0}/b/.sync/lease-fleet' '{0}/at-backup'\n",
            f.0.display()
        ),
    );
    for at in [T0 + 100, T0 + 200] {
        let out = f.lease(HUMAN, "b", at, &["pin", "b"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(f.read("at-backup"), format!("b {} origin\n", at + 300));
        assert_eq!(f.read("b/.sync/since-fleet").trim(), (T0 + 100).to_string());
    }
}

/// `agent-session` tells a caller the process tree does not show from the human, and the drill passes on
/// the human's exit alone: it is stopped next by the lease, which this machine does not hold.
#[test]
fn the_drill_refuses_all_but_the_human() {
    let f = Fleet::new("drill");
    f.lease(HUMAN, "a", T0, &["renew"]);
    f.ready("b", "a", true, true);
    for (caller, rc, why) in [
        (
            AGENT,
            0,
            "this is an agent session (CLAUDE_CODE_SESSION_ID=s-1)",
        ),
        (UNKNOWN, 3, "the process tree does not show who runs this"),
        (HUMAN, 1, "this machine (b) does not hold the lease"),
    ] {
        let verb = ["agent-core", "settings", "agent-session"];
        let who = f.run(caller, "b", T0 + 10, &verb);
        assert_eq!(who.status.code(), Some(rc), "{who:?}");
        let out = f.run(caller, "b", T0 + 10, &["fleet-node", "drill", "failover"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(said(&out).contains(why), "{caller}: {out:?}");
        assert_eq!(f.holders(), ["a", "a"]);
    }
    // The branch has the one commit of a's take: no run above pinned anything.
    let n = git(
        f.path("origin.git"),
        &["rev-list", "--count", "lease/fleet"],
    );
    assert_eq!(n, "1");
}

/// The human's drill moves the real lease: its own pins, run by the drill, pass the same gate. No dispatch
/// pass runs here, so the drill fails past its first pin, and the lease still comes back.
#[test]
fn a_humans_drill_that_fails_brings_the_lease_back() {
    let f = Fleet::new("back");
    f.write(
        "inventory.yml",
        "all:\n  children:\n    fleet_workers:\n      hosts:\n        b:\n          ansible_host: 192.0.2.9\n",
    );
    write_exec(&f.path("bin/pgrep"), "#!/bin/sh\nexit 1\n");
    f.ready("a", "a", true, true);
    f.ready("a", "b", true, true);
    f.lease(HUMAN, "a", T0, &["renew"]);
    let out = f.run(HUMAN, "a", T0 + 10, &["fleet-node", "drill", "failover"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        said(&out).contains("PASS: b holds the lease after"),
        "{out:?}"
    );
    assert!(
        !said(&out).contains("could not pin the lease back"),
        "{out:?}"
    );
    assert_eq!(f.holders(), ["a", "a"]);
    let log = git(f.path("origin.git"), &["log", "--format=%s", "lease/fleet"]);
    assert_eq!(log.matches("pinned by a").count(), 2, "{log}");
}
