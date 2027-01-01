//! fleet-dispatch's verbs, every one native: the front (bin/fleet-dispatch.rs) runs [`main`], which routes a
//! call to `store` (cli.rs) or to one of [`VERBS`].
//! The read verbs (P222: `verdicts`, `report`, `item-tier` and `stopped`) live here:
//! each loads the dispatch conf (dispatch_conf.rs), reads the files its bash did, and prints what reads.rs
//! computes. adopt-prs and validate (adopt.rs, stage.rs) load what their bash did from the same
//! conf; kit and hosts are P221's (worker.rs, hosts.rs); stats
//! and covered are P256's (stats.rs, covered.rs); serve-events is events.rs; the ladder verbs are P220's (ladder.rs,
//! runend.rs, rollup_pass.rs, direct.rs); run-oomed is hostlive.rs; the trainee verbs are P225's (trainee_verbs.rs); promote is
//! P270's (promote.rs).

use super::reads;
use crate::dispatch_constants::{DISPATCH_SKIP_TTL_HOURS, DISPATCH_STARVED_MIN};
use fleet_base::call::say;
use fleet_base::Verb;
use fleet_store::dispatch_conf::{verdicts_file, verdicts_read, Conf, EX_CONFIG};
use fleet_store::stage_hold::{stage_held, stage_line, stages, HOLD_BIN};
use std::path::PathBuf;

pub const VERBS: &[(&str, Verb)] = &[
    ("verdicts", |_| lines(verdicts())),
    ("report", |_| {
        lines(latest(None).and_then(|r| Ok(reads::report_lines(&r, &sig()?))))
    }),
    ("item-tier", item_tier),
    ("record", crate::dispatch::record::verb),
    ("stopped", stopped),
    ("adopt-prs", crate::dispatch::adopt::verb),
    ("validate", crate::dispatch::stage::verb),
    ("stage-finish", crate::dispatch::stage_finish::verb),
    // kit, which a fleet worker answers for the dispatching machine (worker), and hosts, which
    // reads the last probe's snapshot, or every worker now (entry.rs hosts_live_verb).
    ("kit", crate::dispatch::worker::kit),
    // This machine's memory as a start reads it, which the probe asks each worker for (mem).
    ("mem", crate::dispatch::mem::verb),
    // The CPU busy and 15-min load the same probe asks each machine for (load::cpu_read).
    ("cpu-read", crate::dispatch::load::cpu_read_verb),
    ("harness-ready", crate::dispatch::ready::harness_ready),
    ("harness-prep", crate::dispatch::ready::harness_prep),
    ("lane-sandbox", crate::dispatch::ready::lane_sandbox),
    ("hosts", crate::dispatch::hosts::verb),
    ("stats", crate::dispatch::stats::verb),
    ("covered", crate::dispatch::covered::verb),
    ("serve-events", crate::dispatch::events::verb),
    (
        "provider-holds",
        crate::dispatch::ladder::provider_holds_verb,
    ),
    ("run-result", crate::dispatch::ladder::run_result_verb),
    ("run-oomed", crate::dispatch::hostlive::run_oomed_verb),
    ("item-end", crate::dispatch::runend::item_end_verb),
    ("rollup", crate::dispatch::rollup_pass::rollup_verb),
    ("direct-land", crate::dispatch::direct::direct_land_verb),
    ("promote", crate::dispatch::promote::verb),
    ("route", crate::dispatch::routerows::verb),
    // The bash entry's verbs P239a moved, each after the entry's head (entry.rs).
    ("reap", crate::dispatch::entry::reap_verb),
    ("pull-after", crate::dispatch::entry::pull_after_verb),
    ("restore", crate::dispatch::entry::restore_verb),
    ("route-settle", crate::dispatch::entry::route_settle_verb),
    // P239c: the board and machine reads and a hand start.
    ("candidates", crate::dispatch::entry::candidates_verb),
    ("suggest", crate::dispatch::entry::suggest_verb),
    (
        "sprint-stalled",
        crate::dispatch::entry::sprint_stalled_verb,
    ),
    (
        "requested-stalled",
        crate::dispatch::entry::requested_stalled_verb,
    ),
    ("row-state", crate::dispatch::entry::row_state_verb),
    ("starved", crate::dispatch::entry::starved_verb),
    ("start", crate::dispatch::entry::start_verb),
    // P239b: the pass verbs, after the head's lease and forge checks.
    ("run", crate::dispatch::entry::run_verb),
    ("kick", crate::dispatch::entry::kick_verb),
    ("fill", crate::dispatch::entry::fill_verb),
    ("headroom", crate::dispatch::entry::headroom_verb),
    (
        "trainee-reject",
        crate::dispatch::trainee_verbs::reject_verb,
    ),
];

/// The conf, or exit 78 having said why.
fn conf() -> Result<Conf, i32> {
    Conf::load().map_err(|e| {
        say("fleet-dispatch", &e);
        EX_CONFIG
    })
}

fn plan_rules() -> Result<String, i32> {
    conf()?.need("DISPATCH_PLAN_RULES").map_err(|e| {
        say("fleet-dispatch", &e);
        EX_CONFIG
    })
}

/// `verdicts`: each row's latest verdict as a compact JSON line (reads::verdict_lines).
pub fn verdicts() -> Result<Vec<String>, i32> {
    Ok(reads::verdict_lines(&latest(None)?, &plan_rules()?))
}

/// fleet-dispatch's front: `store <op>` (cli.rs), a verb of [`VERBS`], or the usage (`-h`, `--help`; anything else
/// is a bad call, rc 2).
pub fn main(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return super::entry::usage(true);
    };
    if verb == "store" {
        return super::cli::run(rest);
    }
    if let Some((_, run)) = VERBS.iter().find(|(name, _)| name == verb) {
        return run(rest);
    }
    super::entry::usage(!matches!(verb.as_str(), "-h" | "--help"))
}

/// `latest_verdicts`: each row's latest verdict of `file` (none: the store's) as a JSON line;
/// nothing for no verdicts file.
pub(super) fn latest(file: Option<PathBuf>) -> Result<Vec<String>, i32> {
    let c = conf()?;
    let refuse = |e: String| {
        say("fleet-dispatch", &e);
        EX_CONFIG
    };
    // No log (or no log name, as the bats' /dev/null) is no verdicts; any other fault is not.
    let text = match verdicts_read(&file.unwrap_or_else(verdicts_file)) {
        Ok(t) => t,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput
            ) =>
        {
            return Ok(Vec::new())
        }
        Err(e) => return Err(refuse(format!("the verdicts could not be read: {e}"))),
    };
    let tries = c.whole("DISPATCH_FIX_TRIES").map_err(refuse)? as f64;
    let cut = Some((fleet_base::clock::now() - DISPATCH_SKIP_TTL_HOURS * 3600) as f64);
    super::records::latest_verdicts(&text, tries, cut).map_err(|e| {
        say("fleet-dispatch", &e);
        1
    })
}

fn lines(r: Result<Vec<String>, i32>) -> i32 {
    match r {
        Ok(l) => {
            if !l.is_empty() {
                fleet_base::call::emit(l.join("\n"));
            }
            0
        }
        Err(rc) => rc,
    }
}

/// A path the judge's bash may set (`dispatch_conf_load`: environment, live `dispatch.*` setting, conf
/// line), so `report` hashes the files the verdicts were stamped from; None when unset or empty.
fn path_set(c: &Conf, key: &str) -> Option<String> {
    c.get(key).filter(|v| !v.is_empty())
}

/// A key of dispatch-judge.conf (`$AGENTCTL_CONF_DIR`, else ~/.config/agentctl/agents), as the
/// entry sourced it; None when the conf or the key is missing or empty.
fn agent_conf(key: &str) -> Option<String> {
    let dir = std::env::var("AGENTCTL_CONF_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map_or_else(
            || agent_core::session::home().join(".config/agentctl/agents"),
            PathBuf::from,
        );
    let home = agent_core::session::home().display().to_string();
    let text = std::fs::read_to_string(dir.join("dispatch-judge.conf")).unwrap_or_default();
    agent_core::conf::assignments(&text, &home)
        .into_iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

/// A judge setting: `key` of the dispatch conf or environment, else `conf_key` of dispatch-judge.conf.
pub(super) fn judge_conf(key: &str, conf_key: &str) -> Option<String> {
    conf()
        .ok()
        .and_then(|c| path_set(&c, key))
        .or_else(|| agent_conf(conf_key))
}

/// The policy file (DISPATCH_POLICY, else the PROMPT of dispatch-judge.conf) and the capabilities
/// doc (DISPATCH_CAPABILITIES_DOC, else the checkout's `.local/src/docs/capabilities.md`).
pub(super) fn judge_files() -> Result<(PathBuf, PathBuf), i32> {
    let c = conf()?;
    let policy = path_set(&c, "DISPATCH_POLICY")
        .or_else(|| agent_conf("PROMPT"))
        .unwrap_or_default();
    let doc = match path_set(&c, "DISPATCH_CAPABILITIES_DOC") {
        Some(d) => PathBuf::from(d),
        None => fleet_base::checkout::local()
            .map_err(|e| {
                say("fleet-dispatch", &e);
                EX_CONFIG
            })?
            .join("src/docs/capabilities.md"),
    };
    Ok((PathBuf::from(policy), doc))
}

/// `policy_sig` over [`judge_files`].
pub(super) fn sig() -> Result<String, i32> {
    let (policy, doc) = judge_files()?;
    Ok(reads::policy_sig(&policy, &doc))
}

fn item_tier(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        say("fleet-dispatch", "item-tier: needs a slug");
        return 1;
    };
    let cleanup = match conf().and_then(|c| {
        c.need("DISPATCH_CLEANUP_PROJECTS").map_err(|e| {
            say("fleet-dispatch", &e);
            EX_CONFIG
        })
    }) {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let Some(item) = super::sys::show(slug) else {
        say(
            "fleet-dispatch",
            &format!("item-tier: no queue item {slug}"),
        );
        return 1;
    };
    println!("{}", reads::item_tier(&item, &cleanup));
    0
}

/// What holds the whole dispatch, as `stopped` says it (`json`: its object); none while it runs.
pub fn stopped_line(json: bool) -> Option<String> {
    let held = fleet_store::proof::held(&fleet_store::proof::Env::from_env(), "fleet-dispatch");
    crate::stopped_line::stopped(
        held.as_deref(),
        fleet_base::clock::now(),
        DISPATCH_STARVED_MIN,
        json,
    )
}

fn stopped(args: &[String]) -> i32 {
    let json = args.first().is_some_and(|a| a == "--json");
    let line = stopped_line(json);
    let rc = i32::from(line.is_some());
    if let Some(line) = line {
        println!("{line}");
    }
    if !json {
        let out: Vec<String> = stage_rows()
            .iter()
            .filter_map(|r| super::status::stage_line(r))
            .collect();
        if !out.is_empty() {
            println!("{}", out.join("\n"));
        }
    }
    rc
}

/// `<stage> TAB <held line>` for each held stage of the registry (`registry` alone when it names none).
fn stage_rows() -> Vec<String> {
    let all = stages().unwrap_or_default();
    let ids: Vec<&str> = if all.is_empty() {
        vec!["registry"]
    } else {
        all.iter().map(|(s, _)| s.as_str()).collect()
    };
    ids.into_iter()
        .filter_map(|s| {
            let res = all.iter().find(|(id, _)| id == s).map(|(_, r)| r.as_str());
            stage_held(HOLD_BIN, s, res, &[]).map(|out| format!("{s}\t{out}"))
        })
        .collect()
}

/// STAGE's hold line while it is held, read by the dispatcher's own hold tool; None while free.
pub(crate) fn held_line(stage: &str) -> Option<String> {
    stage_line(HOLD_BIN, stage, &[])
}

/// Whether the stage's hold is set, for a native step that stops while it is.
pub(super) fn held(stage: &str) -> bool {
    held_line(stage).is_some()
}

/// Whether hold RES is free for every caller; an agent-hold that cannot answer reads as held.
pub(super) fn hold_free(res: &str) -> bool {
    stage_held(HOLD_BIN, res, Some(res), &["--no-caller"]).is_none()
}
