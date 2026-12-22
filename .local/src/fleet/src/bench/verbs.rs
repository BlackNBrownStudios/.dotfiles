//! fleet-bench's native verbs, registered in the front (`src/bin/fleet-bench.rs`): `canary` (P248),
//! run by bench/canary_cmd, and the findings verbs (P243) `findings`, `health`, `loop` and `respond`,
//! run over findings.rs, findings_text.rs, records.rs and watch.rs. The bash entry never sees them.
//! The findings verbs read the settings the bash entry's globals held: `FLEET_BENCH_DIR` (else the
//! bench store), `KPI_THRESHOLDS`, `TRIAGE_WATCHES`, `TRIAGE_WATCH_STATE`, `SENTINEL_QUARANTINE`,
//! `HEALTH_MANIFEST_CMD` and `BENCH_NOW`.

use super::forecast_verbs::{flow_verb, vs_verb, waits_verb};
use super::{findings, findings_text, flow, records, routes, watch};
use crate::front::Verb;
use crate::queue::add::env;
use fleet_base::json::Value;
use std::path::{Path, PathBuf};

/// The verbs the front runs natively.
pub const VERBS: [(&str, Verb); 8] = [
    ("canary", super::canary_cmd::verb),
    ("findings", findings_verb),
    ("flow", flow_verb),
    ("health", health_verb),
    ("loop", loop_verb),
    ("respond", respond_verb),
    ("vs", vs_verb),
    ("waits", waits_verb),
];

/// The KPI table's 7d, the window `loop` reads. ledger.sh keeps its own LOOP_WINDOW_S until P251.
const LOOP_WINDOW_S: i64 = 7 * 86400; // mechanism: the loop_dark KPI is defined over 7 days, not an operator choice

/// What a `respond` may say it did.
const RESPONSE_ACTIONS: [&str; 5] = ["paged", "asked", "filed-row", "cancelled", "fixed"];

fn fail(e: &str) -> i32 {
    agent_core::settings::say("fleet-bench", e);
    1
}

/// bash's `now`: `BENCH_NOW`, else the clock.
fn now() -> Result<i64, String> {
    match env("BENCH_NOW") {
        Some(v) => v.parse().map_err(|_| format!("BENCH_NOW is no epoch: {v}")),
        None => Ok(fleet_base::clock::now()),
    }
}

/// The bench dir, to read: `FLEET_BENCH_DIR`, else the bench store.
fn bench_dir() -> PathBuf {
    env("FLEET_BENCH_DIR").map_or_else(|| agent_core::store::path("bench"), PathBuf::from)
}

/// The bench dir, to write (`respond`, the one verb here that does): the store's own writer check.
fn bench_write_dir() -> Result<PathBuf, String> {
    match env("FLEET_BENCH_DIR") {
        Some(d) => Ok(d.into()),
        None => agent_core::store_write_dir!("bench").map_err(|e| e.to_string()),
    }
}

fn kpi_file() -> PathBuf {
    env("KPI_THRESHOLDS").map_or_else(
        || {
            let home = env("HOME").unwrap_or_default();
            Path::new(&home).join(".config/agentctl/kpi-thresholds")
        },
        PathBuf::from,
    )
}

/// The finding_* bars over the kpi-thresholds file `file`: its bars with their live kpi.<name>
/// overrides laid in (settings' kpi_lines), over findings::DEFAULTS. An unreadable file is no
/// override; a settings layer that cannot be read is said and is none.
pub fn kpi_limits_at(file: &Path) -> Value {
    let kpi = if std::fs::File::open(file).is_err() {
        String::new()
    } else {
        fleet_base::checkout::settings()
            .and_then(|s| s.kpi_lines(file))
            .unwrap_or_else(|e| {
                agent_core::settings::say("fleet-bench", &e);
                String::new()
            })
    };
    findings::kpi_limits(&kpi)
}

fn limits() -> Result<findings::Limits, String> {
    findings::Limits::of(&kpi_limits_at(&kpi_file()))
}

/// The values of a store file; one that is missing or empty holds none.
pub(crate) fn stored(f: &Path) -> Result<Vec<Value>, String> {
    if std::fs::metadata(f).map_or(true, |m| m.len() == 0) {
        return Ok(Vec::new());
    }
    super::board::values(f)
}

/// The finding episodes begun since `since`, from the findings and responses files of `dir`.
pub fn episodes(
    dir: &Path,
    t: i64,
    since: i64,
    l: &findings::Limits,
) -> Result<Vec<Value>, String> {
    let (f, r) = (
        stored(&dir.join("findings.jsonl"))?,
        stored(&dir.join("responses.jsonl"))?,
    );
    findings::loop_episodes(&f, &r, t, since, l)
}

fn findings_verb(args: &[String]) -> i32 {
    let json = match args.first().map(String::as_str) {
        None | Some("--open") => false,
        Some("--json") => true,
        Some(_) => {
            println!("usage: fleet-bench findings [--open|--json]");
            return 2;
        }
    };
    let open = || -> Result<_, String> {
        let (t, dir) = (now()?, bench_dir());
        let last = std::fs::read_to_string(dir.join("findings.last")).ok();
        let last = last.and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        let store = stored(&dir.join("findings.jsonl"))?;
        let l = limits()?;
        Ok((findings::open(&store, t, &l), findings::stale(t, last, &l)))
    };
    let (rows, stale) = match open() {
        Ok(r) => r,
        Err(e) => {
            if !json {
                println!("findings: the store could not be read, so this is no healthy read");
            }
            return fail(&e);
        }
    };
    match &stale {
        Some(s) if json => agent_core::settings::say("fleet-bench", &format!("findings: {s}")),
        Some(s) => println!("findings: {s}"),
        None => {}
    }
    if json {
        rows.iter().for_each(|r| println!("{}", r.to_json()));
    } else if rows.is_empty() {
        if stale.is_none() {
            println!("findings: none open");
        }
    } else {
        for r in &rows {
            let cost = r.at("cost");
            let cost = if cost.as_str() == Some("") {
                String::new()
            } else {
                format!(" ({})", cost.text())
            };
            let cell = |k: &str| fleet_base::json::tsv_escape(&r.at(k).text());
            println!(
                "{:<8} {:<15} {:<24} {:<15} {}",
                cell("decision_class"),
                cell("rule"),
                cell("scope"),
                format!("since {}", flow::hm(r.at("episode"))),
                cell("conclusion") + &fleet_base::json::tsv_escape(&cost)
            );
        }
    }
    0
}

fn respond_verb(args: &[String]) -> i32 {
    let arg = |i: usize| args.get(i).map_or("", String::as_str);
    let (fact, actor, action, rf) = (arg(0), arg(1), arg(2), arg(3));
    if !is_fact(fact) || actor.is_empty() || !RESPONSE_ACTIONS.contains(&action) {
        println!(
            "usage: fleet-bench respond '<rule> <scope> @<episode>' <actor> <{}> [ref]",
            RESPONSE_ACTIONS.join("|")
        );
        return 2;
    }
    let write = || -> Result<(), String> {
        let (t, dir) = (now()?, bench_write_dir()?);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let rec = records::respond(Value::Num(t as f64), fact, actor, action, rf);
        agent_core::files::append(&dir.join("responses.jsonl"), &(rec.to_json() + "\n"))
            .map_err(|e| format!("responses.jsonl: {e}"))
    };
    write().map_or_else(|e| fail(&e), |()| 0)
}

/// `^[a-z-]+ [^ ]+ @[0-9]+$`: a finding's fact, `<rule> <scope> @<episode>`.
fn is_fact(s: &str) -> bool {
    let p: Vec<&str> = s.split(' ').collect();
    matches!(p[..], [rule, scope, ep]
        if !rule.is_empty()
            && rule.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            && !scope.is_empty()
            && ep.strip_prefix('@').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

fn loop_verb(args: &[String]) -> i32 {
    let mode = args.first().map(String::as_str);
    if !matches!(mode, None | Some("--json" | "--firing")) {
        println!("usage: fleet-bench loop [--json|--firing]");
        return 2;
    }
    let read = || -> Result<(i64, Vec<Value>), String> {
        let (t, dir) = (now()?, bench_dir());
        Ok((t, episodes(&dir, t, t - LOOP_WINDOW_S, &limits()?)?))
    };
    let (t, rows) = match read() {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let text = match mode {
        Some("--json") => rows.iter().map(|r| r.to_json() + "\n").collect(),
        // the daily briefing's Needs you line: one sentence per dark episode still firing, nothing when none
        Some(_) if rows.is_empty() => String::new(),
        Some(_) => match findings_text::loop_firing(t, &rows) {
            Ok(s) => s,
            Err(e) => return fail(&e),
        },
        None if rows.is_empty() => "loop: no finding episodes in 7d\n".to_string(),
        None => match findings_text::loop_text(&rows) {
            Ok(s) => s,
            Err(e) => return fail(&e),
        },
    };
    print!("{text}");
    0
}

/// The first line of a state file, as `read -r` takes it; None when it cannot be read.
fn first_line(path: &str) -> Option<String> {
    let text = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    Some(text.lines().next().unwrap_or("").trim().to_string())
}

/// The fleet's parts joined to the watches that probe them: Sentinel's own `<watch>.state` files
/// beside each part's `flows:` names (HEALTH_MANIFEST_CMD's `parts` and `tags`), so this runs no
/// probe and asks no model. A reading older than the watch's poll window is STALE; a TRIP a live
/// quarantine covers is TRIP/Q.
fn health_rows(t: i64) -> Result<String, String> {
    let cmd = env("HEALTH_MANIFEST_CMD").unwrap_or_else(|| "sentinel-manifest".into());
    let watches = env("TRIAGE_WATCHES")
        .unwrap_or_else(|| agent_core::store::path("watches").display().to_string());
    let state = routes::setting("TRIAGE_WATCH_STATE", &routes::process_env)?;
    let ask = |what: &str, extra: &[&str]| -> Result<String, String> {
        let mut words = cmd.split_whitespace();
        let mut c = std::process::Command::new(words.next().unwrap_or("sentinel-manifest"));
        let out = fleet_base::output(c.args(words).args(extra))
            .map_err(|e| format!("health: cannot read the {what}: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "health: cannot read the {what}: {}",
                err.trim_end()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .to_string())
    };
    let parts = ask("parts list", &["parts"])?;
    if parts.is_empty() {
        return Err("health: the parts list is empty".into());
    }
    let tags = ask("watch tags", &["tags", &watches])?;
    let quarantine = env("SENTINEL_QUARANTINE")
        .unwrap_or_else(|| agent_core::store::path("quarantine").display().to_string());
    let mut read = String::new();
    for line in tags.lines().filter(|l| !l.is_empty()) {
        let (w, p) = line.split_once('\t').unwrap_or((line, ""));
        if w.is_empty() {
            continue;
        }
        let mut s = first_line(&format!("{state}/{w}.state")).unwrap_or_else(|| "new".into());
        let lastrun = first_line(&format!("{state}/{w}.lastrun")).unwrap_or_default();
        if matches!(s.as_str(), "OK" | "TRIP" | "ERROR")
            && watch::is_stale(&format!("{watches}/{w}.yaml"), &lastrun, t)
        {
            s = "STALE".into();
        }
        if s == "TRIP" && watch::quarantined(&quarantine, &state, w, t) {
            s = "TRIP/Q".into();
        }
        read += &format!("{w}\t{p}\t{}\n", if s.is_empty() { "new" } else { &s });
    }
    let read = findings::pending_tags(&read, &watches, &state, t);
    Ok(findings::health_rows(&(parts + "\n"), &read))
}

fn health_verb(args: &[String]) -> i32 {
    let coverage = match args {
        [] => false,
        [a] if a == "--coverage" => true,
        _ => {
            println!("usage: fleet-bench health [--coverage]");
            return 2;
        }
    };
    let rows = now().and_then(health_rows);
    let rows = match rows {
        Ok(r) => r,
        Err(e) => {
            if coverage {
                println!(
                    "unreadable: fleet-bench health could not join the parts to their watches"
                );
            }
            return fail(&e);
        }
    };
    if coverage {
        let gaps = findings::health_coverage(&rows);
        print!("{gaps}");
        return i32::from(!gaps.is_empty());
    }
    let (out, down) = findings_text::health_text(&rows);
    print!("{out}");
    i32::from(down)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_is_rule_scope_and_episode() {
        assert!(is_fact("starved pool:old @1793"));
        assert!(is_fact("host-overload razer @0"));
        for bad in [
            "",
            "starved pool:old",
            "Starved p @1",
            "starved p @",
            "starved p @1x",
            "starved  @1",
            "a b @1 c",
        ] {
            assert!(!is_fact(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_verb_with_a_bad_argument_is_a_usage_error() {
        let a = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(findings_verb(&a(&["--run"])), 2);
        assert_eq!(health_verb(&a(&["--cover"])), 2);
        assert_eq!(loop_verb(&a(&["--now"])), 2);
        assert_eq!(respond_verb(&a(&["starved p @1", "me", "napped"])), 2);
        assert_eq!(respond_verb(&a(&["starved p @1", "", "paged"])), 2);
    }
}
