//! fleet-dispatch's native verbs. The front (bin/fleet-dispatch.rs) runs one after its skew check.
//! The read verbs (P222: `verdicts`, `report`, `row-tries`, `item-tier` and `stopped`) live here:
//! each loads the dispatch conf (conf.rs), reads the files its bash did, and prints what reads.rs
//! computes. adopt-prs and validate (adopt.rs, validate.rs) load what their bash did from the same
//! conf; kit and hosts are P221's (worker.rs, hosts.rs); stats
//! and covered are P256's (stats.rs, covered.rs); the ladder verbs are P220's (ladder.rs,
//! canary.rs, runend.rs, rollup_pass.rs, direct.rs).

use super::reads;
use crate::call::say;
use crate::dispatch_conf::{Conf, EX_CONFIG};
use crate::front::Verb;
use crate::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const VERBS: &[(&str, Verb)] = &[
    ("verdicts", |_| {
        lines(latest(None).and_then(|r| Ok(reads::verdict_lines(&r, &plan_rules()?))))
    }),
    ("report", |_| {
        lines(latest(None).and_then(|r| Ok(reads::report_lines(&r, &sig()?))))
    }),
    ("row-tries", row_tries),
    ("item-tier", item_tier),
    ("stopped", stopped),
    ("adopt-prs", crate::dispatch::adopt::verb),
    ("validate", crate::dispatch::validate::verb),
    // kit, which a fleet worker answers for the dispatching machine (worker), and hosts, whose
    // read of the last probe's snapshot is native and whose live read is the bash entry's.
    ("kit", crate::dispatch::worker::kit),
    ("hosts", crate::dispatch::hosts::verb),
    ("stats", crate::dispatch::stats::verb),
    ("covered", crate::dispatch::covered::verb),
    (
        "provider-holds",
        crate::dispatch::ladder::provider_holds_verb,
    ),
    ("run-log", crate::dispatch::ladder::run_log_verb),
    ("run-result", crate::dispatch::ladder::run_result_verb),
    ("canary-close", crate::dispatch::canary::canary_close_verb),
    ("item-end", crate::dispatch::runend::item_end_verb),
    ("record-end", crate::dispatch::runend::record_end_verb),
    ("rollup", crate::dispatch::rollup_pass::rollup_verb),
    ("direct-land", crate::dispatch::direct::direct_land_verb),
];

/// The verdicts file: `$FLEET_DISPATCH_DIR`, else the agent store's `dispatch` dir.
fn verdicts_file() -> Result<PathBuf, String> {
    let dir = match std::env::var("FLEET_DISPATCH_DIR")
        .ok()
        .filter(|d| !d.is_empty())
    {
        Some(d) => PathBuf::from(d),
        None => agent_core::store::dir("dispatch").map_err(|e| e.to_string())?,
    };
    Ok(dir.join("verdicts.jsonl"))
}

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

/// `latest_verdicts`: each row's latest verdict of `file` (none: the store's) as a JSON line;
/// nothing for no verdicts file.
pub(super) fn latest(file: Option<PathBuf>) -> Result<Vec<String>, i32> {
    let c = conf()?;
    let refuse = |e: String| {
        say("fleet-dispatch", &e);
        EX_CONFIG
    };
    let file = match file {
        Some(f) => f,
        None => verdicts_file().map_err(|e| {
            say("fleet-dispatch", &e);
            2
        })?,
    };
    let Ok(text) = std::fs::read(&file) else {
        return Ok(Vec::new());
    };
    let tries = c.whole("DISPATCH_FIX_TRIES").map_err(refuse)? as f64;
    let ttl = c.need("DISPATCH_SKIP_TTL_HOURS").map_err(refuse)?;
    let hours = match ttl.as_str() {
        "0" => 0,
        t if t.starts_with(|d: char| ('1'..='9').contains(&d))
            && t.bytes().all(|b| b.is_ascii_digit()) =>
        {
            t.parse::<i64>().unwrap_or(0)
        }
        t => {
            return Err(refuse(format!(
                "DISPATCH_SKIP_TTL_HOURS is {t:?}, a whole number of hours (0 for none) in {}",
                c.file().display()
            )))
        }
    };
    let cut = (hours > 0).then(|| (crate::clock::now() - hours * 3600) as f64);
    super::records::latest_verdicts(&String::from_utf8_lossy(&text), tries, cut).map_err(|e| {
        say("fleet-dispatch", &e);
        1
    })
}

fn lines(r: Result<Vec<String>, i32>) -> i32 {
    match r {
        Ok(l) => {
            if !l.is_empty() {
                crate::call::emit(l.join("\n"));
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

/// `policy_sig`: the policy file is DISPATCH_POLICY, else the PROMPT of dispatch-judge.conf; the
/// capabilities doc is DISPATCH_CAPABILITIES_DOC, else the checkout's `.local/src/docs/capabilities.md`.
pub(super) fn sig() -> Result<String, i32> {
    let c = conf()?;
    let policy = path_set(&c, "DISPATCH_POLICY").unwrap_or_else(|| {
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
            .find(|(k, _)| k == "PROMPT")
            .map(|(_, v)| v)
            .unwrap_or_default()
    });
    let doc = match path_set(&c, "DISPATCH_CAPABILITIES_DOC") {
        Some(d) => PathBuf::from(d),
        None => crate::front::local()
            .map_err(|e| {
                say("fleet-dispatch", &e);
                EX_CONFIG
            })?
            .join("src/docs/capabilities.md"),
    };
    Ok(reads::policy_sig(Path::new(&policy), &doc))
}

fn row_tries(args: &[String]) -> i32 {
    let [project, owner, key, item @ ..] = args else {
        say(
            "fleet-dispatch",
            "usage: fleet-dispatch row-tries <project> <owner> <key> [<item>]",
        );
        return 2;
    };
    let run = || -> Result<i64, i32> {
        let tries = conf()?.whole("DISPATCH_FIX_TRIES").map_err(|e| {
            say("fleet-dispatch", &e);
            EX_CONFIG
        })?;
        let file = verdicts_file().map_err(|e| {
            say("fleet-dispatch", &e);
            2
        })?;
        let row = super::verdicts::Row {
            project,
            owner,
            key,
            item: item.first().map_or("", String::as_str),
        };
        Ok(match std::fs::read(&file) {
            Ok(t) => super::verdicts::row_tries(&String::from_utf8_lossy(&t), &row, tries),
            Err(_) => tries,
        })
    };
    match run() {
        Ok(n) => {
            println!("{n}");
            0
        }
        Err(rc) => rc,
    }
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
    let shown = crate::output(
        Command::new("agent-queue")
            .args(["show", slug, "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let item = shown
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| json::parse(String::from_utf8_lossy(&o.stdout).trim()));
    let Some(item) = item else {
        say(
            "fleet-dispatch",
            &format!("item-tier: no queue item {slug}"),
        );
        return 1;
    };
    println!("{}", reads::item_tier(&item, &cleanup));
    0
}

fn stopped(args: &[String]) -> i32 {
    let json = args.first().is_some_and(|a| a == "--json");
    let min = match conf().and_then(|c| {
        c.whole("DISPATCH_STARVED_MIN").map_err(|e| {
            say("fleet-dispatch", &e);
            EX_CONFIG
        })
    }) {
        Ok(m) => m,
        Err(rc) => return rc,
    };
    let held = crate::proof::held(&crate::proof::Env::from_env(), "fleet-dispatch");
    let mut rc = 0;
    if let Some(line) =
        crate::stopped_line::stopped(held.as_deref(), crate::clock::now(), min, json)
    {
        println!("{line}");
        rc = 1;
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

/// stage-hold.sh: the registry file's arrows with an agent-hold resource, as (stage, resource).
fn arrows() -> Option<Vec<(String, String)>> {
    let text = std::fs::read_to_string(agent_core::stages::file()).ok()?;
    let reg = json::parse(&text)?;
    Some(
        reg.at("arrows")
            .items()
            .iter()
            .filter_map(|a| {
                let hold = a.at("hold").as_str().filter(|h| !h.is_empty())?;
                Some((a.at("id").text(), hold.to_string()))
            })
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
            stage_held(s, res).map(|out| format!("{s}\t{out}"))
        })
        .collect()
}

/// stage-hold.sh `stage_held`: the stage's hold line while it is held (a registry that names no hold for
/// it, or an agent-hold that cannot answer, reads as held), None while it is free.
fn stage_held(stage: &str, res: Option<&str>) -> Option<String> {
    let Some(res) = res else {
        return Some(format!(
            "held: {stage} since - by stage-registry: {} names no hold for it, so its switch cannot be read",
            agent_core::stages::file().display()
        ));
    };
    let bin = std::env::var("STAGE_HOLD_BIN")
        .ok()
        .filter(|b| !b.is_empty());
    let out = crate::output(
        Command::new(bin.as_deref().unwrap_or("agent-hold"))
            .args(["check", res])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    match out {
        Ok(o) if o.status.success() => {
            in_loop().then(|| format!("held: {res} since - by human.in_loop: human in loop"))
        }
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

/// stage-hold.sh `stage_in_loop`: whether `human.in_loop` is on; a setting that cannot be read is off,
/// said on stderr. `$STAGE_SETTINGS_BIN get` stands for the settings layer in a test.
fn in_loop() -> bool {
    let read: Result<String, String> = match std::env::var("STAGE_SETTINGS_BIN")
        .ok()
        .filter(|b| !b.is_empty())
    {
        Some(bin) => crate::output(
            Command::new(bin)
                .args(["get", "human.in_loop"])
                .stdin(Stdio::null()),
        )
        .map_err(|e| e.to_string())
        .and_then(|o| {
            let out = [o.stdout.as_slice(), o.stderr.as_slice()].concat();
            seam_value(o.status.success(), String::from_utf8_lossy(&out).trim())
        }),
        None => crate::front::settings().and_then(|s| s.get("human.in_loop")),
    };
    match read.as_ref().map(String::as_str).map_err(String::as_str) {
        Ok("on") => true,
        Ok("off") => false,
        Ok(other) | Err(other) => {
            let last = other.lines().last().unwrap_or("");
            let cut: String = last.chars().take(200).collect();
            eprintln!("stage_held: human.in_loop cannot be read ({cut}), so it reads as off");
            false
        }
    }
}

/// The test seam's answer as stage_in_loop reads it: an exit 0 is `on` or off with nothing to say,
/// any other exit is a setting that cannot be read.
fn seam_value(ok: bool, text: &str) -> Result<String, String> {
    match ok {
        true if text == "on" => Ok("on".to_string()),
        true => Ok("off".to_string()),
        false => Err(text.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settings_bin_that_exits_0_is_on_or_quietly_off_and_a_failed_one_is_a_fault() {
        assert_eq!(seam_value(true, "on"), Ok("on".to_string()));
        assert_eq!(seam_value(true, "maybe"), Ok("off".to_string()));
        // NEGATIVE CONTROL: a failed read stays a fault, which in_loop says on stderr
        assert_eq!(seam_value(false, "on"), Err("on".to_string()));
    }

    #[test]
    fn a_stage_with_no_hold_in_the_registry_reads_as_held_with_why() {
        let l = stage_held("registry", None).unwrap();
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
            stage_held("s", Some("loud")).as_deref(),
            Some("held: loud since 1 by me: why")
        );
        assert_eq!(
            stage_held("s", Some("quiet")).as_deref(),
            Some("held: quiet since - by agent-hold: agent-hold check quiet failed, so the switch cannot be read")
        );
        std::env::remove_var("STAGE_HOLD_BIN");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_registry_names_each_stage_with_a_hold() {
        let dir = std::env::temp_dir().join(format!("dflow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("flow.json");
        std::fs::write(&f, r#"{"arrows":[{"id":"intake"},{"id":"promote","hold":"promote"},{"id":"land","hold":"land"}]}"#).unwrap();
        std::env::set_var("AGENT_FLOW_FILE", &f);
        assert_eq!(
            arrows().unwrap(),
            vec![
                ("promote".to_string(), "promote".to_string()),
                ("land".to_string(), "land".to_string())
            ]
        );
        std::env::set_var("AGENT_FLOW_FILE", dir.join("none"));
        assert_eq!(arrows(), None);
        std::env::remove_var("AGENT_FLOW_FILE");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
