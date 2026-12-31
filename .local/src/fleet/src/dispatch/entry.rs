//! The P239 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): the front, lib/core.sh,
//! lib/row-facts.sh and what is left of lib/adopt.sh and lib/hosts.sh.
//!
//! [`head`] is the bash entry's head for a verb that dispatches: the conf and tier-3 checks (exit 78) and the
//! defaults it exported for the ops it runs (`dispatch_conf_load`, `load_tier3_policy`, row-facts.sh `walk_env`).
//! The verbs moved off the bash so far (P239a) run here after it: `reap` (lib/settle.sh cmd_reap), `pull-after`,
//! `restore` and `route-settle`. The stubs below are the bash verbs still to come (P239b, P239c).

use super::adopt::{forge_ready, lease_held};
use super::switch::{stub, Pass};
use super::{hop, pass, restorepull, sys};
use crate::call::say;
use crate::dispatch_conf::{Conf, EX_CONFIG};
use crate::runtypes::{check::check, RunTypes};
use std::env::{set_var, var_os};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::Instant;

/// DISPATCH_CONF_KEYS: the tuning a dispatching verb needs, each set by the environment, a live `dispatch.*`
/// setting or a conf line. The code holds no default for any: a silent one would run a different fleet.
const CONF_KEYS: &[&str] = &[
    "DISPATCH_PROFILES",
    "DISPATCH_MAX_LOAD",
    "DISPATCH_HOST_MEM_MIN_PCT",
    "DISPATCH_SLICE_BURST_MIB",
    "DISPATCH_YOUNG_SESSION_MIB",
    "DISPATCH_FIX_TRIES",
    "DISPATCH_CLEANUP_PROJECTS",
    "DISPATCH_PLAN_RULES",
];

/// The conf keys the ops read from the environment (walk_env); the rest they read through dispatch_conf.rs.
const EXPORTED: &[&str] = &[
    "DISPATCH_PROFILES",
    "DISPATCH_CLEANUP_PROJECTS",
    "DISPATCH_FIX_TRIES",
];

/// The registries the head names for `agent-core settings` and the ops, each a conf path.
const REGISTRIES: &[(&str, &str)] = &[
    ("DISPATCH_WORKERS", ".config/fleet-dispatch/workers.json"),
    ("DISPATCH_KINDS", ".config/fleet-dispatch/kinds.json"),
    ("DISPATCH_CLASSES", ".config/fleet-dispatch/classes.json"),
];

/// UNATTENDED_TIER_CEILING: tier 3 (CI, gates, runners, build and deploy, harness, tooling) never gets a merging
/// session from a worker, whatever workers.json says: the human's decision of 2026-10-27, after a dispatched session
/// spent 50 minutes on a `ci:` row. Raising it is a conversation, not a config edit. Tier 3 runs unattended only
/// through the red-fix gate (policy.md "Tier"), which agent-land enforces; the ceiling holds board fill (picks,
/// workers, walk facts), not the harness.
const TIER_CEILING: &str = "2"; // mechanism: the human's ruling, not a tuning

/// What the head read that a verb's pass needs: MAX_LOAD scaled by the machine level, and WAKE_SETTLE_MIN.
pub(super) struct Head {
    max_load: String,
    wake_settle_min: String,
}

/// `k` set for this process and its children when the environment has none: a value already there wins (the
/// runner, the tests).
fn default_env(k: &str, v: impl AsRef<OsStr>) {
    if var_os(k).is_none() {
        set_var(k, v);
    }
}

/// The head a dispatching verb runs first, before any lease or forge check: Err is the line to say, exit 78
/// ([`refused`]). A worker's verb (`restore --here`) runs none: a worker carries no private overlay.
pub(super) fn head() -> Result<Head, String> {
    default_env("DISPATCH_CONF", Conf::path());
    for (k, rel) in REGISTRIES {
        default_env(k, sys::or_home(k, rel));
    }
    let conf = Conf::load()?;
    let missing: Vec<&str> = CONF_KEYS
        .iter()
        .copied()
        .filter(|k| conf.get(k).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{} does not set {} (each a bare KEY=VALUE line, no trailing comment); that conf is the one home of the dispatch tuning and the code holds no default",
            Conf::path().display(),
            missing.join(" ")
        ));
    }
    for k in EXPORTED {
        if let Some(v) = conf.get(k) {
            default_env(k, v);
        }
    }
    // The project pages' #dispatch/off tags, unless the environment sets it: the same setting from another home.
    if var_os("DISPATCH_OFF_PROJECTS").is_none() {
        set_var("DISPATCH_OFF_PROJECTS", crate::switches::off_list()?);
    }
    // The settle window is how far back the load gate counts starts: an empty one would count every start.
    let wake_settle_min = conf.wake_settle_min()?;
    if wake_settle_min.is_empty() || !wake_settle_min.bytes().all(|b| b.is_ascii_digit()) {
        return Err("pace.WAKE_SETTLE_MIN is not a whole number of minutes (settings get pace.WAKE_SETTLE_MIN)".into());
    }
    let max_load = conf.max_load()?;
    tier3()?;
    default_env("LAB_STAGES", crate::stage_check::ladder_text());
    set_var("VERDICTS", sys::dir().join("verdicts.jsonl"));
    set_var("UNATTENDED_TIER_CEILING", TIER_CEILING);
    // Every registry lookup reads dispatch's map, a child's forge lookup too (au-33).
    let map = sys::map_path();
    set_var("DISPATCH_PROJECT_MAP", &map);
    set_var("PROJECT_MAP_FILE", &map);
    Ok(Head {
        max_load,
        wake_settle_min,
    })
}

/// load_tier3_policy: DISPATCH_T3_SKIP, DISPATCH_T3_OBSERVER and DISPATCH_CLEANUP_NOT, each the environment's when
/// not empty, else classes.json `tier3`'s. All three must be set: an empty pattern matches every row.
fn tier3() -> Result<(), String> {
    let classes = sys::or_home("DISPATCH_CLASSES", ".config/fleet-dispatch/classes.json");
    let keys = [
        ("DISPATCH_T3_SKIP", "skip"),
        ("DISPATCH_T3_OBSERVER", "observer"),
        ("DISPATCH_CLEANUP_NOT", "cleanup_not"),
    ];
    let empty = |k: &str| crate::env_set(k).is_none();
    if keys.iter().any(|(k, _)| empty(k)) {
        let read = std::fs::read_to_string(&classes).ok();
        let v = read
            .as_deref()
            .and_then(crate::json::parse)
            .unwrap_or_default();
        for (k, field) in keys {
            if empty(k) {
                set_var(k, super::key_text(v.at("tier3"), field));
            }
        }
    }
    if keys.iter().any(|(k, _)| empty(k)) {
        return Err(format!(
            "tier3 skip, observer and cleanup_not are not all set in {classes}"
        ));
    }
    Ok(())
}

/// A head that refused: its line said, exit 78.
fn refused(why: &str) -> i32 {
    say(sys::TOOL, why);
    EX_CONFIG
}

/// The reap's pass, the settings lib/settle.sh passed it: each the environment's when set, else its default.
fn reap_pass(head: &Head) -> Result<Pass, String> {
    let env = |k: &str, d: &str| crate::env_set(k).unwrap_or_else(|| d.to_string());
    let secs = |k: &str| {
        crate::env_set(k)
            .map(|v| {
                v.trim()
                    .parse()
                    .map_err(|_| format!("reap: {k} {v} is not whole seconds"))
            })
            .transpose()
    };
    // A run-type file that fails its check reads no run's witness, and says why.
    let run_types = sys::run_types();
    let faults = check(&run_types);
    for f in &faults {
        eprintln!("run-types: {f}");
    }
    let mut pass = Pass {
        dir: sys::dir(),
        fleet_host: crate::hosts::this_host(),
        harnesses: sys::harnesses(),
        proc_dir: env("DISPATCH_PROC", "/proc").into(),
        parked_dir: crate::env_set("PARKED_DIR").map_or_else(
            || agent_core::store::env_dir("CLAUDE_ACCT_PARKED_DIR", "parked"),
            PathBuf::from,
        ),
        panes: sys::dir().join("panes"),
        panel_secs: crate::hosts::panel_secs(),
        reap_grace: secs("DISPATCH_REAP_GRACE")?,
        reap_confirm: secs("DISPATCH_REAP_CONFIRM")?,
        profiles: if faults.is_empty() {
            Some(RunTypes::load(&run_types)?)
        } else {
            None
        },
        ..Pass::default()
    };
    let p = &mut pass.pace;
    (p.max_load, p.wake_settle_min) = (head.max_load.clone(), head.wake_settle_min.clone());
    p.loadavg = env("DISPATCH_LOADAVG", "/proc/loadavg");
    p.proc_stat = env("DISPATCH_PROC_STAT", "/proc/stat");
    p.cpus_allowed = env("DISPATCH_CPUS_ALLOWED", "");
    p.cpu_samples = sys::or_home("DISPATCH_CPU_SAMPLES", ".cache/fleet-dispatch/cpu-samples");
    p.notes_ingest = sys::or_home("DISPATCH_NOTES_INGEST", ".local/state/notes/ingest.jsonl");
    p.run_types = run_types;
    Ok(pass)
}

/// `fleet-dispatch reap`: one reap at a time under $DIR/.reap (reaploop.rs cmd_reap). Off the lease holder it runs
/// there (holder_hop), never twice: a deploy step on the tools host failed on it (after-deploy-7260).
pub fn reap_verb(args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    if let Err((said, rc)) = lease_held("reap") {
        say(sys::TOOL, &said);
        return if rc == 1 && crate::env_set("FLEET_DISPATCH_HOP").is_none() {
            hop::holder_hop("reap", args)
        } else {
            1
        };
    }
    if let Err((said, _)) = forge_ready("reap") {
        say(sys::TOOL, &said);
        return 1;
    }
    let mut pass = match reap_pass(&head) {
        Ok(p) => p,
        Err(e) => {
            say(sys::TOOL, &e);
            return 1;
        }
    };
    pass.reap_by = super::stats::REAP_BY.into();
    pass.run.begun = Some(Instant::now());
    pass::reap(&mut pass)
}

/// `fleet-dispatch pull-after ID [--queue-only]` (restorepull.rs cmd_pull_after), on the lease holder alone.
pub fn pull_after_verb(args: &[String]) -> i32 {
    if let Err(e) = head() {
        return refused(&e);
    }
    if let Err((said, _)) = lease_held("pull-after").and_then(|()| forge_ready("pull-after")) {
        say(sys::TOOL, &said);
        return 1;
    }
    pass::said(restorepull::cmd_pull_after(
        &mut Pass::default(),
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    ))
}

/// `fleet-dispatch restore [--server S] [--dry-run] [--here] [--defer]` (restorepull.rs cmd_restore). A worker's
/// `restore --here` loads no conf.
pub fn restore_verb(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("--here") {
        if let Err(e) = head() {
            return refused(&e);
        }
    }
    pass::said(restorepull::cmd_restore(
        &mut Pass::default(),
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    ))
}

/// `fleet-dispatch route-settle <words>`: routerows.rs's settle move (pass.rs route_settle), the words its suffix.
pub fn route_settle_verb(args: &[String]) -> i32 {
    if let Err(e) = head() {
        return refused(&e);
    }
    let mut pass = Pass {
        dir: sys::dir(),
        ..Pass::default()
    };
    pass::said(pass::route_settle(
        &mut pass,
        &format!(" {}", args.join(" ")),
    ))
}

stub! {
/// lib/row-facts.sh:81 `cmd_candidates`, a verb the bash entry runs.
"P239" cmd_candidates(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:200 `cmd_hosts`, a verb the bash entry runs.
"P239" cmd_hosts(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:97 `cmd_requested_stalled`, a verb the bash entry runs.
"P239" cmd_requested_stalled(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:105 `cmd_row_state`, a verb the bash entry runs.
"P239" cmd_row_state(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:96 `cmd_sprint_stalled`, a verb the bash entry runs.
"P239" cmd_sprint_stalled(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:248 `cmd_suggest`, a verb the bash entry runs.
"P239" cmd_suggest(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }
