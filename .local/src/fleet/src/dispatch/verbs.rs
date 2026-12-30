//! fleet-dispatch's native verbs. The front (bin/fleet-dispatch.rs) runs one after its skew check.
//! The read verbs (P222: `verdicts`, `report`, `item-tier` and `stopped`) live here:
//! each loads the dispatch conf (dispatch_conf.rs), reads the files its bash did, and prints what reads.rs
//! computes. adopt-prs and validate (adopt.rs, validate.rs) load what their bash did from the same
//! conf; kit and hosts are P221's (worker.rs, hosts.rs); stats
//! and covered are P256's (stats.rs, covered.rs); serve-events is events.rs; the ladder verbs are P220's (ladder.rs,
//! runend.rs, rollup_pass.rs, direct.rs); run-oomed is hostlive.rs; the trainee verbs are P225's (trainee_verbs.rs); promote is
//! P270's (promote.rs).

use super::reads;
use crate::dispatch_conf::{verdicts_file, Conf, EX_CONFIG};
use crate::dispatch_constants::{DISPATCH_SKIP_TTL_HOURS, DISPATCH_STARVED_MIN};
use crate::front::Verb;
use fleet_base::call::say;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const VERBS: &[(&str, Verb)] = &[
    ("verdicts", |_| lines(verdicts())),
    ("report", |_| {
        lines(latest(None).and_then(|r| Ok(reads::report_lines(&r, &sig()?))))
    }),
    ("item-tier", item_tier),
    ("record", crate::dispatch::record::verb),
    ("stopped", stopped),
    ("adopt-prs", crate::dispatch::adopt::verb),
    ("validate", crate::dispatch::validate::verb),
    // kit, which a fleet worker answers for the dispatching machine (worker), and hosts, whose
    // read of the last probe's snapshot is native and whose live read is the bash entry's.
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
    ("trainee-patch", crate::dispatch::trainee_verbs::patch_verb),
    (
        "trainee-review",
        crate::dispatch::trainee_verbs::review_verb,
    ),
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

/// The bash entry of the checkout this binary runs from, for the verbs still bash: a tool of this
/// crate runs one through it, never through whatever `fleet-dispatch` its PATH names.
pub fn bash_entry() -> Result<PathBuf, String> {
    let exe = fleet_base::checkout::own_path().map_err(|e| e.to_string())?;
    Ok(crate::front::bash_dir(&exe, "fleet-dispatch")?.join("fleet-dispatch"))
}

/// `latest_verdicts`: each row's latest verdict of `file` (none: the store's) as a JSON line;
/// nothing for no verdicts file.
pub(super) fn latest(file: Option<PathBuf>) -> Result<Vec<String>, i32> {
    let c = conf()?;
    let refuse = |e: String| {
        say("fleet-dispatch", &e);
        EX_CONFIG
    };
    let Ok(text) = std::fs::read(file.unwrap_or_else(verdicts_file)) else {
        return Ok(Vec::new());
    };
    let tries = c.whole("DISPATCH_FIX_TRIES").map_err(refuse)? as f64;
    let cut = Some((fleet_base::clock::now() - DISPATCH_SKIP_TTL_HOURS * 3600) as f64);
    super::records::latest_verdicts(&String::from_utf8_lossy(&text), tries, cut).map_err(|e| {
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
    let held = crate::proof::held(&crate::proof::Env::from_env(), "fleet-dispatch");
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

/// The factory definition's directory ([`agent_core::factory::dir`]), or a held script's `AGENT_FACTORY_DIR`.
pub(crate) fn definition_dir() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(held) = fleet_base::test_util::calls::var("AGENT_FACTORY_DIR") {
        return held.into();
    }
    agent_core::factory::dir()
}

/// stage-hold.sh: the pipeline's arrows with an agent-hold resource, as (stage, resource); None while the
/// factory definition does not load.
fn arrows() -> Option<Vec<(String, String)>> {
    let reg = agent_core::stages::read_at(&definition_dir()).ok()?;
    Some(
        reg.arrows
            .into_iter()
            .filter(|a| !a.hold.is_empty())
            .map(|a| (a.id, a.hold))
            .collect(),
    )
}

/// `<stage> TAB <held line>` for each held stage of the registry (`registry` alone when it names none).
fn stage_rows() -> Vec<String> {
    let all = arrows().unwrap_or_default();
    let ids: Vec<&str> = if all.is_empty() {
        vec!["registry"]
    } else {
        all.iter().map(|(s, _)| s.as_str()).collect()
    };
    ids.into_iter()
        .filter_map(|s| {
            let res = all.iter().find(|(id, _)| id == s).map(|(_, r)| r.as_str());
            stage_held(&hold_bin(), s, res, &[]).map(|out| format!("{s}\t{out}"))
        })
        .collect()
}

pub(crate) fn hold_bin() -> String {
    std::env::var("STAGE_HOLD_BIN")
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "agent-hold".into())
}

/// STAGE's hold line while it is held, read by BIN with FLAGS (`--for <name>...`, the names a grant knows the caller by).
pub(crate) fn stage_line(bin: &str, stage: &str, flags: &[&str]) -> Option<String> {
    let all = arrows().unwrap_or_default();
    let res = all.iter().find(|(id, _)| id == stage);
    stage_held(bin, stage, res.map(|(_, r)| r.as_str()), flags)
}

/// STAGE's hold line while it is held, read by the dispatcher's own hold tool; None while free.
pub(crate) fn held_line(stage: &str) -> Option<String> {
    stage_line(&hold_bin(), stage, &[])
}

/// Whether the stage's hold is set, for a native step that stops while it is.
pub(super) fn held(stage: &str) -> bool {
    held_line(stage).is_some()
}

/// Whether hold RES is free for every caller; an agent-hold that cannot answer reads as held.
pub(super) fn hold_free(res: &str) -> bool {
    stage_held(&hold_bin(), res, Some(res), &["--no-caller"]).is_none()
}

/// stage-hold.sh `stage_held`: the stage's hold line while it is held (a registry that names no hold for
/// it, or an agent-hold that cannot answer, reads as held), None while it is free.
fn stage_held(bin: &str, stage: &str, res: Option<&str>, flags: &[&str]) -> Option<String> {
    let Some(res) = res else {
        return Some(format!(
            "held: {stage} since - by stage-registry: the pipeline of {}/factory.json names no hold for it, so its switch cannot be read",
            definition_dir().display()
        ));
    };
    let out = fleet_base::output(
        Command::new(bin)
            .args(["check", res])
            .args(flags)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    match out {
        Ok(o) if o.status.success() => None,
        out => {
            let text = out.map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim_end_matches('\n')
                    .to_string()
            });
            Some(match text {
                Ok(t) if !t.is_empty() => t,
                _ => format!("held: {res} since - by agent-hold: agent-hold check {res} failed, so the switch cannot be read"),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_with_no_hold_in_the_registry_reads_as_held_with_why() {
        let l = stage_held(&hold_bin(), "registry", None, &[]).unwrap();
        assert!(
            l.starts_with("held: registry since - by stage-registry: "),
            "{l}"
        );
        assert!(l.ends_with("names no hold for it, so its switch cannot be read"));
    }

    #[test]
    fn a_hold_check_that_fails_reads_as_held_and_one_that_says_nothing_is_named() {
        let dir = std::env::temp_dir().join(format!("dverbs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("hold");
        std::fs::write(
            &bin,
            "#!/bin/sh\n[ \"$2\" = loud ] && echo 'held: loud since 1 by me: why'\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        std::env::set_var("STAGE_HOLD_BIN", &bin);
        assert_eq!(
            stage_held(&hold_bin(), "s", Some("loud"), &[]).as_deref(),
            Some("held: loud since 1 by me: why")
        );
        assert_eq!(
            stage_held(&hold_bin(), "s", Some("quiet"), &[]).as_deref(),
            Some("held: quiet since - by agent-hold: agent-hold check quiet failed, so the switch cannot be read")
        );
        std::env::remove_var("STAGE_HOLD_BIN");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_registry_names_each_stage_with_a_hold() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        );
        std::env::set_var("AGENT_FACTORY_DIR", fixture);
        assert_eq!(
            arrows().unwrap(),
            ["promote", "dispatch", "land"].map(|s| (s.to_string(), s.to_string()))
        );
        std::env::set_var("AGENT_FACTORY_DIR", std::env::temp_dir().join("dflow-none"));
        assert_eq!(arrows(), None);
        std::env::remove_var("AGENT_FACTORY_DIR");
    }
}
