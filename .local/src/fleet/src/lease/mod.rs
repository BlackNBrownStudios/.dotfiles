//! fleet-lease: the one machine that runs the fleet's singleton lanes, chosen by a lease in the agent
//! store (usage.txt). A lease is the branch lease/<name> on the store's remotes, taken by a push
//! without force, so exactly one of two takers lands; this machine's own record of it is
//! `.sync/lease-<name>`, "<holder> <expires> <remote>", which the network-free verbs read.
//! Design and runbook: ~/.local/src/agent-queue/docs/lease.md.

mod take;
mod verbs;

#[cfg(test)]
mod tests;

use crate::core_cli::print_lines;
use std::fs::File;
use std::path::PathBuf;
use take::Took;

const FLEET_LEASE_USAGE: &str = include_str!("usage.txt");

/// A lapsed holder's lanes move within TTL_S. Renewal writes only once half of it is gone, so the
/// branch grows by under 600 small commits a day.
const TTL_S: i64 = 300; // mechanism: the lease's lifetime, the renew timer's cadence times five
/// A holder this far from expiry passes the gate with no network call.
const MARGIN_S: i64 = 60; // mechanism: one renew cadence
/// A pinned lease whose holder is down leaves its singletons, Sentinel among them, running nowhere, and
/// Sentinel cannot page its own holder's death. So every other machine's renew pages urgent once the
/// lease is this far past its expiry, and clears the page when a holder renews it. The holder renews with
/// half the TTL left each minute, so a live one never gets here: killing it pages within TTL_S + this +
/// one renew, 7 min. A home outage takes ntfy down too; Sentinel's off-site dead-man covers that.
const LAPSE_PAGE_S: i64 = 60; // mechanism: one renew cadence past expiry, so a renew still in flight never pages
/// The textfiles the singleton lanes publish (`agent-core prom publish` and promtext): fleet-bench, fleet-state, claude-acct,
/// day-log; fleet-bench also writes fleet_after_merge.prom. A machine another holds the lease from removes
/// them: its lanes no longer run, and a copy left behind is a second, frozen reading of each fleet gauge
/// (razer's fleet_bench.prom from the 2026-11-19 handover, ar-4358). A new writer goes here or in
/// fleet_lease.bats's every-node list, which fails until it is in one. FLEET_LEASE_TEXTFILES overrides it.
const TEXTFILES: &str = "fleet_bench.prom fleet_projects.prom fleet_after_merge.prom fleet_sessions.prom claude_acct.prom day_log.prom";
/// product-metrics' outputs: its lane holds the tools lease, so a machine without it removes these.
const TOOLS_TEXTFILES: &str = "store_reviews.prom store_sales.prom sentry_issues.prom";
/// The verbs a unit's `fleet-lease <word>` may name that are no lane.
const VERBS: &[&str] = &[
    "renew",
    "held",
    "tenure",
    "holder",
    "status",
    "check",
    "pin",
    "log",
    "units",
    "singletons",
    "homes",
];
/// The fleet lease's persistent singleton units with no conf; FLEET_LEASE_UNITS overrides it.
const UNITS: &str = "agent-web.service";

/// `date +%H:%M` of an epoch, in the local zone.
fn hm(t: i64) -> String {
    fleet_base::clock::local_clock(t)
}

/// A lane or host name the verbs take: letters, digits and `@._-`.
fn lane_word(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-".contains(c))
}

fn die(msg: &str) -> i32 {
    fleet_base::die("fleet-lease", 2, msg)
}

fn words(var: &str, default: &str) -> Vec<String> {
    fleet_base::var_or(var, default)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// This machine, its store and settings, and the one lease the methods act on ([`Lease::use_lease`]),
/// with what the last take or read of it found.
pub(crate) struct Lease {
    me: String,
    store: PathBuf,
    sync: PathBuf,
    /// Its own bare repo, so a lease fetch never touches the store's refs or races store-sync's fetch.
    ldir: PathBuf,
    leases: Vec<String>,
    /// The leases that stay on the holder they name. `tools` is not one: it has no pin and stays where
    /// the tools are, taken by any machine fleet-node tools passes once it lapses.
    pinned: Vec<String>,
    urls: (String, String),
    key: String,
    conf_dir: PathBuf,
    lock: Option<File>,
    name: String,
    pin_by: Option<String>,
    holder: String,
    held_to: i64,
    read_on: String,
    source: String,
    take_why: String,
    prev: String,
    failed: bool,
}

impl Lease {
    fn from_env() -> Lease {
        let home = agent_core::session::home().display().to_string();
        let store = agent_core::store::root();
        let sync = store.join(".sync");
        let conf = crate::store_remote::conf_path(&home);
        Lease {
            me: fleet_store::hosts::this_host(),
            ldir: sync.join("lease.git"),
            store,
            sync,
            leases: words("FLEET_LEASE_NAMES", "fleet tools"),
            pinned: std::env::var("FLEET_LEASE_PINNED")
                .unwrap_or_else(|_| "fleet".into())
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            urls: crate::store_remote::urls(&conf),
            key: crate::store_remote::key_path(&home),
            conf_dir: agent_core::conf::runner_dir(),
            lock: None,
            name: "fleet".into(),
            pin_by: None,
            holder: String::new(),
            held_to: 0,
            read_on: String::new(),
            source: String::new(),
            take_why: String::new(),
            prev: String::new(),
            failed: false,
        }
    }

    fn now(&self) -> i64 {
        fleet_base::env_set("FLEET_LEASE_NOW")
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(agent_core::now)
    }

    fn use_lease(&mut self, name: &str) {
        self.name = name.to_string();
    }

    fn refname(&self) -> String {
        format!("refs/heads/lease/{}", self.name)
    }

    fn local(&self) -> PathBuf {
        self.sync.join(format!("lease-{}", self.name))
    }

    fn since(&self) -> PathBuf {
        self.sync.join(format!("since-{}", self.name))
    }

    /// A peer that must never hold the lease: one without what the holder runs (agent-web, hub, notes).
    /// home-config's fleet-worker role writes it from fleet_lease.
    fn nolease(&self) -> PathBuf {
        self.sync.join("no-lease")
    }

    fn peer(&self) -> bool {
        self.sync.join("peer").is_file()
    }

    fn pinned(&self) -> bool {
        self.pinned.contains(&self.name)
    }

    /// The conf's `key` for `lane`, empty when it has no conf or sets none.
    fn conf_value(&self, lane: &str, key: &str) -> String {
        agent_core::conf::runner_value_in(&self.conf_dir, lane, key).unwrap_or_default()
    }

    /// A lane is a singleton unless its conf says SCOPE=every-node.
    fn singleton(&self, lane: &str) -> bool {
        self.conf_value(lane, "SCOPE") != "every-node"
    }

    /// The lease the lane's conf names (LEASE=), fleet when it names none or one that is not a lease.
    fn lease_of(&self, lane: &str) -> String {
        let l = self.conf_value(lane, "LEASE");
        if self.leases.contains(&l) {
            l
        } else {
            "fleet".into()
        }
    }

    /// "<holder> <expires> <remote>" of the last lease of this name this machine wrote or read.
    fn record(&self) -> Option<(String, String, String)> {
        let text = std::fs::read_to_string(self.local()).ok()?;
        let mut w = text.lines().next()?.split_whitespace().map(str::to_string);
        Some((
            w.next()?,
            w.next().unwrap_or_default(),
            w.next().unwrap_or_default(),
        ))
    }

    /// The record's expiry, None when it has none that is a number.
    fn record_exp(&self) -> Option<i64> {
        self.record()?.1.parse().ok()
    }

    fn save(&self, h: &str, e: i64, r: &str) {
        let f = self.local();
        let r = std::fs::create_dir_all(&self.sync)
            .and_then(|()| agent_core::files::replace(&f, format!("{h} {e} {r}\n")));
        agent_core::files::report_write(&f, r);
    }

    /// The last lease this machine wrote or read says it holds it `secs` past now.
    fn held(&self, secs: i64) -> bool {
        self.record().is_some_and(|(h, e, _)| {
            h == self.me && e.parse::<i64>().is_ok_and(|e| e > self.now() + secs)
        })
    }

    /// The last lease this machine wrote or read names it, lapsed or not.
    fn own_record(&self) -> bool {
        self.record().is_some_and(|(h, _, _)| h == self.me)
    }

    /// This machine's record runs past `exp`.
    fn outlives(&self, exp: i64) -> bool {
        self.record_exp().is_some_and(|e| e > exp)
    }

    /// A take by this machine starts a new tenure (since-<lease>, read by fleet-lease tenure) unless both
    /// its own record (`mine`) and the remote (`prev`) already named it: a renewal, or a retake of its own
    /// lapsed lease after a stalled renewer. A lease taken from another, or pinned here, starts one.
    fn tenure(&self, holder: &str, mine: bool, prev: &str) {
        if holder == self.me && !(mine && prev == self.me) {
            let f = self.since();
            agent_core::files::report_write(&f, std::fs::write(&f, format!("{}\n", self.now())));
        }
    }

    /// "<holder> holds the <lease> lease until HH:MM", or for a lapsed pinned lease that it is pinned
    /// there and waits for it (the human moves it: fleet-lease pin).
    fn held_by(&self) -> String {
        if self.held_to > self.now() {
            format!(
                "{} holds the {} lease until {}",
                self.holder,
                self.name,
                hm(self.held_to)
            )
        } else {
            format!(
                "the {} lease is pinned to {}, whose lease lapsed at {} (it moves only by fleet-lease pin)",
                self.name,
                self.holder,
                hm(self.held_to)
            )
        }
    }

    /// This machine's lease lock, held to exit (or until dropped), so the timer and a gate never race.
    fn lock(&mut self) -> bool {
        let wait = crate::env_i64("FLEET_LEASE_LOCK_WAIT_S", 30).max(0); // mechanism: a lock wait under the gate's run
        let open = std::fs::create_dir_all(&self.sync).and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(self.sync.join("lease.lock"))
        });
        let Ok(f) = open else { return false };
        let got = match f.try_lock() {
            Ok(()) => Some(f),
            Err(_) => {
                agent_core::files::flock_within(f, agent_core::files::Mode::Exclusive, wait as u64)
                    .ok()
                    .flatten()
            }
        };
        self.lock = got;
        self.lock.is_some()
    }

    /// Why this machine may not take the current lease, None when it may: the tools lease asks
    /// `fleet-node tools` (local, no network), and any other lease asks nothing more.
    fn lacks(&self) -> Option<String> {
        if self.name != "tools" {
            return None;
        }
        let node = fleet_base::env_set("FLEET_LEASE_NODE").unwrap_or_else(|| sibling("fleet-node"));
        let o = match fleet_base::output(
            std::process::Command::new(&node)
                .arg("tools")
                .stdin(std::process::Stdio::null()),
        ) {
            Ok(o) if o.status.success() => return None,
            Ok(o) => format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
            Err(e) => format!("{node}: {e}"),
        };
        Some(
            o.lines()
                .next()
                .filter(|l| !l.is_empty())
                .unwrap_or("fleet-node tools failed")
                .to_string(),
        )
    }
}

/// A tool beside this one in the checkout's bin, else the one on PATH.
fn sibling(tool: &str) -> String {
    fleet_base::checkout::local().map_or_else(
        |_| tool.to_string(),
        |l| l.join("bin").join(tool).display().to_string(),
    )
}

/// The args after the verb with each `--lease <name>` taken out, the lease it names put in use.
fn pick_lease(l: &mut Lease, rest: &[String]) -> Result<Vec<String>, i32> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < rest.len() {
        if rest[i] != "--lease" {
            out.push(rest[i].clone());
            i += 1;
            continue;
        }
        match rest.get(i + 1).filter(|n| l.leases.contains(n)) {
            Some(n) => l.use_lease(n),
            None => return Err(die(&format!("usage: --lease <{}>", l.leases.join("|")))),
        }
        i += 2;
    }
    Ok(out)
}

/// fleet-lease's front: the verb, else a lane to gate.
pub fn cli(args: &[String]) -> i32 {
    let mut l = Lease::from_env();
    let verb = args.first().map_or("", String::as_str);
    let rest = &args[args.len().min(1)..];
    match verb {
        "renew" => l.cmd_renew(),
        "homes" => verbs::homes(),
        "-h" | "--help" => {
            print!("{FLEET_LEASE_USAGE}");
            0
        }
        "" => die(&format!(
            "usage: fleet-lease <lane> | renew | held | tenure | holder | status [--json] | check | log | units | singletons | homes | pin <host> (held, tenure, holder, status, check, log, units, singletons and pin take --lease <{}>)",
            l.leases.join("|")
        )),
        "held" | "tenure" | "status" | "pin" | "check" => match pick_lease(&mut l, rest) {
            Ok(a) => match verb {
                "held" => l.cmd_held(&a),
                "tenure" => l.cmd_tenure(&a),
                "status" => l.cmd_status(a.first().is_some_and(|f| f == "--json")),
                "check" => l.cmd_check(),
                _ => l.cmd_pin(&a),
            },
            Err(rc) => rc,
        },
        "holder" | "units" | "singletons" | "log" => match pick_lease(&mut l, rest) {
            Ok(a) if !a.is_empty() => die(&format!("usage: fleet-lease {verb} [--lease L]")),
            Ok(_) => match verb {
                "holder" => l.cmd_holder(),
                "units" => print_lines(l.units()),
                "singletons" => print_lines(l.singletons()),
                _ => l.cmd_log(),
            },
            Err(rc) => rc,
        },
        lane => l.cmd_gate(lane),
    }
}

impl Lease {
    fn cmd_gate(&mut self, lane: &str) -> i32 {
        if !lane_word(lane) {
            return die("usage: fleet-lease <lane> | renew | held | status [--json] | check");
        }
        if !self.singleton(lane) {
            return 0;
        }
        let name = self.lease_of(lane);
        self.use_lease(&name);
        match self.gate_ready(lane) {
            Err(rc) => rc,
            Ok(true) => 0,
            Ok(false) => self.gate_take(lane),
        }
    }

    /// Whether this machine holds the lease for `lane` with no take (true), or must take it (false);
    /// Err(rc) when it may not hold it or cannot tell. Holds the lease lock once it gets past the margin.
    fn gate_ready(&mut self, lane: &str) -> Result<bool, i32> {
        let (me, name) = (self.me.clone(), self.name.clone());
        if self.nolease().is_file() {
            eprintln!(
                "fleet-lease: {me} never holds the {name} lease ({}), so it skips {lane}",
                self.nolease().display()
            );
            return Err(1);
        }
        if self.held(MARGIN_S) {
            return Ok(true);
        }
        if !self.peer() {
            eprintln!(
                "fleet-lease: {} is not a peer clone (store-sync join), so {me} cannot hold the {name} lease and skips {lane}",
                self.store.display()
            );
            return Err(2);
        }
        if !self.lock() {
            let wait = crate::env_i64("FLEET_LEASE_LOCK_WAIT_S", 30);
            eprintln!(
                "fleet-lease: the lease lock is busy past {wait}s, so {me} skips {lane} this time"
            );
            return Err(2);
        }
        // Another gate or the timer may have taken it while this one waited.
        if self.held(MARGIN_S) {
            return Ok(true);
        }
        if let Some(why) = self.lacks() {
            eprintln!("fleet-lease: {lane} needs the {name} lease and {me} lacks what it holds ({why}), so it skips {lane}");
            return Err(1);
        }
        Ok(false)
    }

    /// Take the lease for `lane` under the lock: 0 taken, 1 another holds it, 2 no remote answered.
    fn gate_take(&mut self, lane: &str) -> i32 {
        let (me, name) = (self.me.clone(), self.name.clone());
        match self.take(&me) {
            Took::Held => {
                eprintln!(
                    "fleet-lease: {me} took the {name} lease on {} until {} for {lane}",
                    self.source,
                    hm(self.now() + TTL_S)
                );
                0
            }
            Took::Other => {
                eprintln!(
                    "fleet-lease: {lane} is a singleton and {}, so {me} skips it",
                    self.held_by()
                );
                1
            }
            _ => {
                eprintln!(
                    "fleet-lease: no remote of the store answered with a current lease, so {me} cannot tell who holds the {name} lease and skips {lane} ({})",
                    self.take_why
                );
                2
            }
        }
    }
}
