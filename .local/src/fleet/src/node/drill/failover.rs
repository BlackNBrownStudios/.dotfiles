//! `fleet-node drill failover [--taker HOST] [--dry-run]`: prove another peer can hold the fleet lease,
//! then pin it back. It was the bash program `fleet-failover-drill`.
//!
//! The human runs it on the lease holder; an agent session is refused, since the drill moves the lease by
//! `fleet-lease pin`, which only the human runs. It pins the lease to the taker (pin renews on both
//! machines, so the holder's singletons stop and the taker's start within a minute); nothing running is
//! touched, because a session needs no lease. Then it checks, on the taker, that the lease is held, a
//! dispatch pass ran, the agents Endpoints name the taker, and a page leaves it. Then it pins the lease
//! back here. Any exit after the first pin pins it back (the guard's Drop), so a failed drill never leaves
//! the lease away from its home. A run that moves the lease writes each line, timestamped, to the drills
//! store as fleet-failover-<holder>-<stamp>.txt, which store-sync carries to every peer (ar-12667).
//! Design and results: the plan how-do-we-fully-twinkling-wirth, P2, and the pin from the plan
//! pasted-content-id-6936-still-missing-golden-lecun, P1; runbook docs/operations/fleet-failover.md.

use super::sleep_s;
use crate::ask::sys::{run as sh, Opt, Ran};
use crate::node::Ctx;
use fleet_base::json::{self, Value};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: fleet-node drill failover [--taker HOST] [--dry-run]";

const HELP: &str = include_str!("failover.txt");

/// A pin moves the lease at once; a machine whose renew the pin could not reach takes it at its next
/// fleet-lease.timer run, a minute on. Both waits are that plus slack.
const LEASE_WAIT_S: i64 = 180; // mechanism: fleet-lease.timer's minute plus slack
/// A dispatch pass runs on the dispatch timer's cadence; give it two.
const PASS_WAIT_S: i64 = 900; // mechanism: two dispatch timer periods
/// No event says "that peer now holds the lease", so one loop asks at this cadence, bounded by the waits.
const POLL_S: i64 = 10; // mechanism: the one sampling cadence of both wait loops

/// One drill run. Dropping it while the lease is away pins it back here.
struct Drill {
    me: String,
    taker: String,
    away: bool,
    evidence: Option<PathBuf>,
    poll: i64,
}

impl Drill {
    /// Say it, and once the drill moves anything append it, timestamped, to the evidence file in the
    /// drills store, so any peer, and a session that cannot run the drill, reads how the last one went.
    fn say(&self, msg: &str) {
        crate::out_line(msg);
        if let Some(f) = &self.evidence {
            let line = format!("{} {msg}\n", fleet_base::clock::utc_z(agent_core::now()));
            let mut o = std::fs::OpenOptions::new();
            let _ = o
                .create(true)
                .append(true)
                .open(f)
                .map(|mut h| h.write_all(line.as_bytes()));
        }
    }

    /// `FAIL: <msg>`, and the drill's exit code.
    fn fail(&self, msg: &str) -> i32 {
        self.say(&format!("FAIL: {msg}"));
        1
    }

    fn pass(&self, msg: &str) {
        self.say(&format!("PASS: {msg}"));
    }

    /// `words` run on the taker through fleet-host-run, each argument quoted there.
    fn on_taker(&self, words: &[&str], o: &Opt) -> Ran {
        let hr = fleet_store::hosts::host_run();
        let mut w: Vec<&str> = vec![hr.as_str(), self.taker.as_str()];
        w.extend_from_slice(words);
        sh(&w, o)
    }

    /// True once `host` holds the lease, false at the deadline.
    fn wait_holder(&self, host: &str, wait: i64) -> bool {
        let end = Instant::now() + Duration::from_secs(wait.max(0).unsigned_abs());
        while Instant::now() < end {
            if holder() == host {
                return true;
            }
            sleep_s(self.poll);
        }
        false
    }
}

impl Drop for Drill {
    fn drop(&mut self) {
        if !self.away {
            return;
        }
        self.away = false;
        if !pin(&self.me) {
            let me = self.me.clone();
            self.say(&format!(
                "WARN: could not pin the lease back to {me}: run fleet-lease pin {me}"
            ));
        }
    }
}

/// `fleet-lease pin <host>`, all it prints dropped.
fn pin(host: &str) -> bool {
    sh(&["fleet-lease", "pin", host], &Opt::silent()).ok()
}

/// Who holds the lease on origin, per `fleet-lease status --json`; empty when none reads.
fn holder() -> String {
    let r = sh(&["fleet-lease", "status", "--json"], &Opt::quiet());
    json::parse(&r.out).map_or_else(String::new, |v| holder_of(&v))
}

/// The holder the first reached and live remote names, empty for none.
fn holder_of(v: &Value) -> String {
    v.at("remotes")
        .items()
        .iter()
        .find(|r| r.at("reached").truthy() && r.at("live").truthy())
        .map(|r| r.at("holder"))
        .filter(|h| h.truthy())
        .map_or_else(String::new, Value::text)
}

/// The global addresses `ip -o addr show` lists, each without its prefix length.
fn addrs(ip_out: &str) -> Vec<String> {
    ip_out
        .lines()
        .filter_map(|l| l.split_whitespace().nth(3))
        .map(|a| a.split('/').next().unwrap_or("").to_string())
        .filter(|a| !a.is_empty())
        .collect()
}

/// Every address the record names is one of the taker's, and it names at least one: a leftover address
/// of the old holder is the fault.
fn record_ok(rec: &[&str], ips: &[String]) -> bool {
    !rec.is_empty() && rec.iter().all(|a| ips.iter().any(|ip| ip == a))
}

/// `date -u +%Y%m%d-%H%M` from a `utc_z` stamp.
fn file_stamp(z: &str) -> String {
    format!(
        "{}-{}",
        z[..10].replace('-', ""),
        z[11..16].replace(':', "")
    )
}

/// The drill's exit code: 0 when both moves held (or the dry run's preconditions did), 1 on a FAIL,
/// 2 on a usage error.
pub(super) fn run(c: &Ctx, args: &[String]) -> i32 {
    let (val, dry) = match super::flags(args, "--taker", HELP, USAGE) {
        Ok(f) => f,
        Err(code) => return code,
    };
    let mut d = Drill {
        me: c.me.clone(),
        taker: val.unwrap_or_default(),
        away: false,
        evidence: None,
        poll: crate::env_i64("DRILL_POLL_S", POLL_S),
    };
    if let Err(code) = human_on_holder(&d).and_then(|()| pick_taker(&mut d)) {
        return code;
    }
    let (me, taker) = (d.me.clone(), d.taker.clone());
    if !dry {
        d.evidence = agent_core::store_write_dir!("drills").ok().and_then(|dir| {
            let stamp = file_stamp(&fleet_base::clock::utc_z(agent_core::now()));
            std::fs::create_dir_all(&dir).ok()?;
            Some(dir.join(format!("fleet-failover-{me}-{stamp}.txt")))
        });
    }
    d.pass(&format!(
        "preconditions: {me} holds the lease, {taker} is lease-ready"
    ));
    if dry {
        return 0;
    }
    let t0 = agent_core::now();
    let lease_wait = crate::env_i64("DRILL_LEASE_WAIT_S", LEASE_WAIT_S);
    let pass_wait = crate::env_i64("DRILL_PASS_WAIT_S", PASS_WAIT_S);
    let checks = take(&mut d, t0, lease_wait)
        .and_then(|()| wait_pass(&d, t0, pass_wait))
        .and_then(|()| check_record(&d, c))
        .and_then(|()| test_page(&d))
        .and_then(|()| pin_back(&mut d, t0, lease_wait));
    checks.err().unwrap_or(0)
}

/// Err(1) unless a human runs the drill on the lease holder.
fn human_on_holder(d: &Drill) -> Result<(), i32> {
    // Exit 1 is the only "no agent session": a verb that fails otherwise (no agent-core on PATH) refuses too.
    let who = sh(
        &["agent-core", "settings", "agent-session"],
        &Opt::default(),
    );
    if who.code == 0 {
        return Err(d.fail(&format!(
            "an agent session ({}) never moves the lease: the human runs the drill (ask with capability: fleet-lease-pin)",
            who.out.trim_end_matches('\n')
        )));
    }
    if who.code != 1 {
        return Err(d.fail(&format!(
            "cannot tell whether this is an agent session (agent-core settings agent-session exit {}), so the drill moves nothing",
            who.code
        )));
    }
    let (h, me) = (holder(), &d.me);
    if h != *me {
        return Err(d.fail(&format!(
            "this machine ({me}) does not hold the lease: run the drill on the holder ({h})"
        )));
    }
    Ok(())
}

/// The taker (the first other lease-ready peer when none was named), Err(1) when it cannot take the lease.
fn pick_taker(d: &mut Drill) -> Result<(), i32> {
    let ready = super::super::peers::ready_names().unwrap_or_else(|| {
        eprintln!("fleet-node: the lease-ready store is not registered");
        Vec::new()
    });
    if d.taker.is_empty() {
        d.taker = ready
            .iter()
            .find(|n| **n != d.me)
            .cloned()
            .unwrap_or_default();
    }
    let taker = d.taker.clone();
    if taker.is_empty() {
        return Err(d.fail("no other lease-ready peer: fleet-node peers"));
    }
    if !ready.contains(&taker) {
        return Err(d.fail(&format!("{taker} is not lease-ready: fleet-node peers")));
    }
    if !fleet_store::hosts::roster()
        .iter()
        .any(|r| r.at("name").text() == taker)
    {
        return Err(d.fail(&format!(
            "{taker} is not in the fleet roster, so the drill cannot reach it"
        )));
    }
    if sh(&["pgrep", "-f", "(^|/)agent-land [0-9]"], &Opt::silent()).ok() {
        return Err(d.fail("an agent-land is running: wait for the landing to finish"));
    }
    Ok(())
}

/// Pin the lease to the taker and wait until it, and its own gate, say it holds it.
fn take(d: &mut Drill, t0: i64, lease_wait: i64) -> Result<(), i32> {
    let taker = d.taker.clone();
    d.away = true;
    if !pin(&taker) {
        return Err(d.fail(&format!(
            "fleet-lease pin {taker} failed: fleet-lease status"
        )));
    }
    d.say(&format!("pinned the lease to {taker}"));
    if !d.wait_holder(&taker, lease_wait) {
        return Err(d.fail(&format!(
            "{taker} did not take the lease within {lease_wait}s (holder: {})",
            holder()
        )));
    }
    d.pass(&format!(
        "{taker} holds the lease after {}s",
        agent_core::now() - t0
    ));
    if !d.on_taker(&["fleet-lease", "held"], &muted()).ok() {
        return Err(d.fail(&format!(
            "{taker}'s own gate says it does not hold the lease"
        )));
    }
    d.pass(&format!("{taker}'s gate agrees"));
    Ok(())
}

/// Opt with the child's stdout dropped.
fn muted() -> Opt<'static> {
    Opt {
        mute: true,
        ..Opt::default()
    }
}

/// Wait for a dispatch pass on the taker: its hosts.json written since the pin.
fn wait_pass(d: &Drill, t0: i64, pass_wait: i64) -> Result<(), i32> {
    let taker = &d.taker;
    let end = Instant::now() + Duration::from_secs(pass_wait.max(0).unsigned_abs());
    let stat = r#"stat -c %Y "$HOME/.local/state/agentctl/dispatch/hosts.json""#;
    while Instant::now() < end {
        let r = d.on_taker(&["bash", "-c", stat], &Opt::quiet());
        let at = r.out.trim().parse::<i64>().ok().filter(|_| r.ok());
        if at.unwrap_or(0) >= t0 {
            d.pass(&format!("a dispatch pass ran on {taker}"));
            return Ok(());
        }
        sleep_s(d.poll);
    }
    Err(d.fail(&format!(
        "no dispatch pass ran on {taker} within {pass_wait}s (its hosts.json is older than the pin)"
    )))
}

/// The agents Endpoints record names only the taker's addresses.
fn check_record(d: &Drill, c: &Ctx) -> Result<(), i32> {
    let taker = &d.taker;
    // iproute2, not hostname -I: that flag is net-tools', and an Arch taker's hostname is inetutils'.
    let ipr = d.on_taker(
        &["ip", "-o", "addr", "show", "scope", "global"],
        &Opt::quiet(),
    );
    let ips = addrs(if ipr.ok() { &ipr.out } else { "" });
    // The credential agent-web-record patches the record with, so a worker reads it through its scoped kubeconfig.
    // Unreadable, kubectl's own default ($KUBECONFIG, else ~/.kube/config) is fleet_kubeconfig's.
    let scoped = fleet_base::var_or(
        "FLEET_KUBECONFIG_SCOPED",
        &c.under_home(".config/schedules-sync/kubeconfig"),
    );
    let env = [("KUBECONFIG", scoped.as_str())];
    let get = "kubectl --context home-k3s --request-timeout=10s -n agents get endpoints agents -o";
    let mut words: Vec<&str> = get.split(' ').collect();
    words.push("jsonpath={.subsets[*].addresses[*].ip}");
    let set = usize::from(std::fs::File::open(&scoped).is_ok());
    let o = Opt {
        env: &env[..set],
        ..Opt::quiet()
    };
    let rec = sh(&words, &o).out.trim_end_matches('\n').to_string();
    let words: Vec<&str> = rec.split_whitespace().collect();
    if !record_ok(&words, &ips) {
        let shown = fleet_base::text::or_none(&rec);
        return Err(d.fail(&format!(
            "the agents Endpoints name '{shown}', not only addresses of {taker} ({})",
            ips.join(" ")
        )));
    }
    d.pass(&format!("the agents Endpoints name {taker} ({rec})"));
    Ok(())
}

/// A low test page sent from the taker.
fn test_page(d: &Drill) -> Result<(), i32> {
    let taker = &d.taker;
    let page = format!(
        "Test page from {taker}, which holds the fleet lease for the drill. Nothing to do."
    );
    let w = ["agent-notify", "-p", "low", "-t", "Failover drill", &page];
    if !d.on_taker(&w, &muted()).ok() {
        return Err(d.fail(&format!("agent-notify failed on {taker}")));
    }
    d.pass(&format!(
        "a test page left {taker}: confirm it reached the phone"
    ));
    Ok(())
}

/// Pin the lease back here and wait until this machine holds it again.
fn pin_back(d: &mut Drill, t0: i64, lease_wait: i64) -> Result<(), i32> {
    let me = d.me.clone();
    d.say(&format!("pin back: the lease returns to {me}"));
    if !pin(&me) {
        return Err(d.fail(&format!("fleet-lease pin {me} failed: fleet-lease status")));
    }
    if !d.wait_holder(&me, lease_wait) {
        return Err(d.fail(&format!(
            "{me} does not hold the lease again within {lease_wait}s (holder: {})",
            holder()
        )));
    }
    d.away = false;
    d.pass(&format!(
        "{me} holds the lease again after {}s in all",
        agent_core::now() - t0
    ));
    d.say("DONE: both moves held");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holder_is_the_first_reached_live_remote() {
        let v = json::parse(
            r#"{"remotes":[{"reached":false,"live":true,"holder":"a"},{"reached":true,"live":true,"holder":"b"}]}"#,
        )
        .unwrap();
        assert_eq!(holder_of(&v), "b");
        let none =
            json::parse(r#"{"remotes":[{"reached":true,"live":true,"holder":null}]}"#).unwrap();
        assert_eq!(holder_of(&none), "");
    }

    #[test]
    fn addrs_cut_the_prefix_length() {
        let out = "2: eth0    inet 10.0.0.1/24 brd 10.0.0.255 scope global eth0\n3: wlan0    inet 192.0.2.9/24 scope global wlan0\n";
        assert_eq!(addrs(out), vec!["10.0.0.1", "192.0.2.9"]);
    }

    #[test]
    fn a_record_must_name_only_the_takers_addresses() {
        let ips = vec!["10.0.0.1".to_string(), "192.0.2.9".to_string()];
        assert!(record_ok(&["192.0.2.9"], &ips));
        assert!(record_ok(&["10.0.0.1", "192.0.2.9"], &ips));
        assert!(!record_ok(&["192.0.2.9", "192.0.2.77"], &ips));
        assert!(!record_ok(&[], &ips));
    }

    #[test]
    fn file_stamp_is_utc_day_and_minute() {
        assert_eq!(file_stamp("2026-12-31T18:31:45Z"), "20261231-1831");
    }
}
