//! `agentctl list`: the runners by lane with each one's STATE, LAST and NEXT, the runners hold lead, the
//! lanes another machine's lease runs (read from that holder), and the confs that do not load;
//! `list --md`, the catalog from the confs alone; `list --rows`, what a holder answers a peer.

use super::conf::{self, Agent};
use super::unit::{self, Hold};
use super::{fmt_dur, Env};
use std::collections::{BTreeMap, HashMap};
use std::process::{Command, Stdio};

/// Seconds `list` waits on a lease holder's rows over ssh before it says the holder did not answer; well
/// inside a person's wait, and the holder's own list takes about a second.
const HOLDER_READ_S: &str = "20";

/// The confs in the conf dir, each loaded or its reason.
fn load_all(env: &Env) -> Vec<(String, Result<Agent, String>)> {
    env.names()
        .into_iter()
        .map(|n| {
            let a = conf::load(env, &n);
            (n, a)
        })
        .collect()
}

/// While a runners hold stands, its line and the CRITICAL runners that still start through it, and the
/// HOLD_SELF ones that read it themselves; nothing while none does.
fn hold_lead(confs: &[(String, Result<Agent, String>)]) -> Vec<String> {
    let Hold::Held { line, res, .. } = unit::runners_held(true) else {
        return vec![];
    };
    let mut out = vec![format!(
        "{line} - no oneshot runner starts until: kblab hold release {res}"
    )];
    let with = |k: &str| -> Vec<&str> {
        confs
            .iter()
            .filter(|(_, a)| a.as_ref().is_ok_and(|a| a.get(k) == "yes"))
            .map(|(n, _)| n.as_str())
            .collect()
    };
    let crit = with("CRITICAL");
    if !crit.is_empty() {
        out.push(format!("still starting (CRITICAL=yes): {}", crit.join(" ")));
    }
    let own = with("HOLD_SELF");
    if !own.is_empty() {
        out.push(format!(
            "still starting, reading the hold itself (HOLD_SELF=yes): {}",
            own.join(" ")
        ));
    }
    out
}

/// A call's `exit` as jq's `\(.exit // "?")` prints it.
fn exit_text(v: Option<&crate::json::Value>) -> String {
    match v {
        None => "?".into(),
        Some(v) if !v.truthy() => "?".into(),
        Some(v) => match (v.as_str(), v.as_f64()) {
            (Some(s), _) => s.to_string(),
            (_, Some(f)) if f.fract() == 0.0 => format!("{}", f as i64),
            _ => v.to_json(),
        },
    }
}

/// Per KIND=call agent, its newest calls.jsonl row by `at` (local ISO time, so a string compare orders
/// it): `(at, verdict)`, the verdict OK, ERROR (exit 0 with is_error) or EXIT <code>. A KIND=call agent
/// writes no last-outcome: its caller runs it, and each call is one line in calls.jsonl (ar-7877). A
/// line that is not JSON is skipped, so one torn append does not blank every call agent's LAST.
fn call_last(text: &str) -> HashMap<String, (String, String)> {
    let mut out: HashMap<String, (String, String)> = HashMap::new();
    for line in text.lines() {
        let Some(c) = crate::json::parse(line) else {
            continue;
        };
        let (Some(agent), Some(at)) = (
            c.get("agent").and_then(|v| v.as_str()),
            c.get("at").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        if out.get(agent).is_some_and(|(prev, _)| at < prev.as_str()) {
            continue;
        }
        let exit = c.get("exit");
        let zero = exit.and_then(|v| v.as_f64()) == Some(0.0);
        let err = matches!(c.get("is_error"), Some(crate::json::Value::Bool(true)));
        let verdict = match (zero, err) {
            (true, false) => "OK".to_string(),
            (true, true) => "ERROR".to_string(),
            _ => format!("EXIT {}", exit_text(exit)),
        };
        out.insert(agent.to_string(), (at.to_string(), verdict));
    }
    out
}

/// The call agents' last calls, read only when a conf is a call.
fn calls_of(confs: &[(String, Result<Agent, String>)]) -> HashMap<String, (String, String)> {
    let any = confs
        .iter()
        .any(|(_, a)| a.as_ref().is_ok_and(|a| a.get("KIND") == "call"));
    if !any {
        return HashMap::new();
    }
    std::fs::read_to_string(crate::calls::path())
        .map(|t| call_last(&t))
        .unwrap_or_default()
}

/// The LAST column: "<verdict> <age>", or "-" with none. A call agent's comes from its last call (a
/// verdict alone when its `at` does not parse), any other's from its last-outcome file.
fn last(
    env: &Env,
    name: &str,
    kind: &str,
    now: i64,
    calls: &HashMap<String, (String, String)>,
) -> String {
    if kind == "call" {
        let Some((at, verdict)) = calls.get(name) else {
            return "-".into();
        };
        return match crate::clock::epoch_of(at) {
            Some(t) => format!("{verdict} {}", fmt_dur(now - t.min(now))),
            None => verdict.clone(),
        };
    }
    let f = env.outcome_file(name);
    let Ok(bytes) = std::fs::read(&f) else {
        return "-".into();
    };
    if bytes.is_empty() {
        return "-".into();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(12)]);
    let age = super::mtime(&f).map_or(0, |m| now - m);
    format!("{} {}", head.trim_end_matches('\n'), fmt_dur(age))
}

/// This machine's own STATE, LAST and NEXT for one runner, tab-separated.
fn row(
    env: &Env,
    name: &str,
    a: &Agent,
    now: i64,
    calls: &HashMap<String, (String, String)>,
) -> String {
    let mut state = unit::of(name, "ActiveState");
    match state.as_str() {
        "active" => state = "running".into(),
        "inactive" | "" => state = "idle".into(),
        _ => {}
    }
    if a.get("KIND") == "call" {
        state = "call".into();
    }
    if a.get("ENABLED") == "no" && state != "running" {
        state = "off".into();
    }
    let next = unit::next_run(name);
    format!(
        "{state}\t{}\t{}",
        last(env, name, a.get("KIND"), now, calls),
        if next.is_empty() { "-" } else { &next }
    )
}

/// `list --rows`: one "<name>\t<state>\t<last>\t<next>" line per runner whose conf loads, this machine's
/// own: what a peer's holder read takes of the lanes this machine's lease runs.
pub(crate) fn rows(env: &Env) -> Vec<String> {
    let confs = load_all(env);
    let calls = calls_of(&confs);
    let now = agent_core::now();
    confs
        .iter()
        .filter_map(|(n, a)| {
            Some(format!(
                "{n}\t{}",
                row(env, n, a.as_ref().ok()?, now, &calls)
            ))
        })
        .collect()
}

/// The singleton confs' names by the lease each names.
fn lease_members(confs: &[(String, Result<Agent, String>)]) -> BTreeMap<String, Vec<String>> {
    let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (n, a) in confs {
        if let Ok(a) = a {
            if a.get("SCOPE") == "singleton" {
                members
                    .entry(a.get("LEASE").to_string())
                    .or_default()
                    .push(n.clone());
            }
        }
    }
    members
}

/// Lease `l`'s check code and, when another machine holds it (code 1), its holder as fleet-lease names it.
fn holder_of(l: &str) -> (i32, String) {
    let (rc, _) = unit::lease_held(l);
    if rc != 1 {
        return (rc, String::new());
    }
    let (hrc, out) = crate::code_and_out(
        Command::new("fleet-lease")
            .args(["holder", "--lease", l])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    (
        rc,
        if hrc == 0 {
            out.trim_end_matches('\n').to_string()
        } else {
            String::new()
        },
    )
}

/// `agentctl list --rows` on `holder`, None when it gives no rows.
fn ask_holder(holder: &str) -> Option<String> {
    let (rc, out) = crate::code_and_out(
        Command::new("timeout")
            .args([
                "-k",
                "2",
                HOLDER_READ_S,
                "fleet-host-run",
                holder,
                "agentctl",
                "list",
                "--rows",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    (rc == 0 && out.contains('\t')).then(|| out.trim_end_matches('\n').to_string())
}

/// For each lease a singleton conf here names that another machine holds, its holder's rows for those
/// lanes (`agentctl list --rows` there, through fleet-host-run, one read per holder), and one lead line
/// per such lease saying whose rows they are. The lane's runs, outcomes and timer are the holder's; this
/// machine's copy is its last tenure's, days old after a handover (ar-7982). A holder that gives no rows
/// reads `unread`, never this machine's copy. No holder known shows this machine's rows under a line
/// saying so; no fleet-lease (a Mac) reads every row here.
fn holder_rows(
    confs: &[(String, Result<Agent, String>)],
) -> (Vec<String>, HashMap<String, String>) {
    let members = lease_members(confs);
    let me = crate::hosts::this_host();
    let mut lead = vec![];
    let mut held_by: HashMap<String, String> = HashMap::new();
    let mut answers: HashMap<String, Option<String>> = HashMap::new();
    for (l, names) in &members {
        let (rc, mut holder) = holder_of(l);
        // A holder named for this machine is its own lapsed record: no holder is known.
        if holder == me {
            holder.clear();
        }
        if holder.is_empty() {
            if rc == 1 || rc == 2 {
                lead.push(format!("{l} lease: no holder known (fleet-lease status --lease {l}), so its singleton lanes show this machine's own rows"));
            }
            continue;
        }
        let got = answers
            .entry(holder.clone())
            .or_insert_with(|| ask_holder(&holder));
        lead.push(match got {
            Some(_) => format!("{l} lease: its singleton lanes run on {holder}; their rows are read there"),
            None => format!("{l} lease: {holder} holds it and gave no rows (no answer, or an agentctl with no list --rows), so its singleton lanes read unread"),
        });
        for n in names {
            held_by.insert(n.clone(), "unread\t-\t-".into());
        }
        for line in got.as_deref().unwrap_or("").lines() {
            let (n, rest) = line.split_once('\t').unwrap_or((line, line));
            if !n.is_empty() && names.iter().any(|m| m == n) {
                held_by.insert(n.to_string(), rest.to_string());
            }
        }
    }
    (lead, held_by)
}

/// `list`: the runners by lane.
pub(crate) fn plain(env: &Env) -> Vec<String> {
    let confs = load_all(env);
    let mut out = hold_lead(&confs);
    if confs.is_empty() {
        out.push(format!(
            "(no agents configured at {})",
            env.conf_dir.display()
        ));
        return out;
    }
    let w = confs
        .iter()
        .map(|(n, _)| n.chars().count())
        .max()
        .unwrap_or(0)
        .max(4);
    let calls = calls_of(&confs);
    let (lead, held_by) = holder_rows(&confs);
    out.extend(lead);
    let fmt = |a: &str, b: &str, c: &str, d: &str, e: &str| {
        format!("  {a:<w$}  {b:<8} {c:<14} {d:<13} {e}")
    };
    out.push(fmt("NAME", "STATE", "LAST", "NEXT", "PURPOSE"));
    let cols: usize = crate::env_set("COLUMNS")
        .and_then(|c| c.parse().ok())
        .unwrap_or(160);
    // One row per runner, even under `watch`: the purpose is cut to the terminal.
    let cut = if cols > w + 44 { cols - w - 44 } else { 20 };
    let now = agent_core::now();
    for lane in &env.lanes {
        let mut header = false;
        for (n, a) in &confs {
            let Ok(a) = a else { continue };
            if a.get("LANE") != lane {
                continue;
            }
            let r = held_by
                .get(n)
                .cloned()
                .unwrap_or_else(|| row(env, n, a, now, &calls));
            let f: Vec<&str> = r.splitn(3, '\t').collect();
            if !header {
                out.push(lane.clone());
                header = true;
            }
            let desc: String = a.get("DESCRIPTION").chars().take(cut).collect();
            out.push(fmt(
                n,
                f.first().copied().unwrap_or(""),
                f.get(1).copied().unwrap_or(""),
                f.get(2).copied().unwrap_or(""),
                &desc,
            ));
        }
    }
    out.extend(trailers(&confs, w));
    out
}

/// The confs whose SKILL resolves to nothing, then the invalid ones, each under its heading.
fn trailers(confs: &[(String, Result<Agent, String>)], w: usize) -> Vec<String> {
    let mut out = vec![];
    let lost: Vec<String> = confs
        .iter()
        .filter_map(|(n, a)| {
            let a = a.as_ref().ok().filter(|a| a.get("SKILL_FOUND") == "no")?;
            Some(format!("  {n:<w$}  SKILL={}", a.get("SKILL")))
        })
        .collect();
    if !lost.is_empty() {
        out.push("skill not found (the runner still runs)".into());
        out.extend(lost);
    }
    let bad: Vec<String> = confs
        .iter()
        .filter_map(|(n, a)| {
            let e = a.as_ref().err()?;
            Some(format!("  {n:<w$}  {}", e.lines().last().unwrap_or("")))
        })
        .collect();
    if !bad.is_empty() {
        out.push("invalid (reload skips these)".into());
        out.extend(bad);
    }
    out
}

/// `list --md`: the runner catalog as one markdown table, from the confs alone (no systemd), so it
/// prints the same on any machine. PIPELINES.md points here instead of copying it.
pub(crate) fn md(env: &Env) -> Vec<String> {
    let confs = load_all(env);
    let mut out = vec![
        "| Runner | Lane | Trigger | Role | Priority | Skill | Model | Effect | Purpose |"
            .to_string(),
        "|---|---|---|---|---|---|---|---|---|".to_string(),
    ];
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    for lane in &env.lanes {
        for (n, a) in &confs {
            let Ok(a) = a else { continue };
            if a.get("LANE") != lane {
                continue;
            }
            let (kind, sched, effect, role) = (
                a.get("KIND"),
                a.get("SCHEDULE"),
                a.get("EFFECT"),
                a.get("ROLE"),
            );
            let mut skill = a.get("SKILL").to_string();
            if a.get("SKILL_FOUND") == "no" {
                skill.push_str(" (not found)");
            }
            let mut trigger = match kind {
                "call" => "called by its caller".to_string(),
                "persistent" => "always on".to_string(),
                _ if !sched.is_empty() => format!("`{sched}`"),
                _ => "started by another runner".to_string(),
            };
            if a.get("ENABLED") == "no" {
                trigger.push_str(" (disabled)");
            }
            // A model shows only where one runs: EFFECT=none runs none, and a conf with no ROLE launches
            // none, even one that acts.
            let mut model = a.get("MODEL").to_string();
            let mut route = a.get("ROUTE");
            if effect == "none" || role.is_empty() {
                model = "-".into();
                route = "";
            } else if model.is_empty() {
                model = "not in conf".into();
            }
            if !route.is_empty() {
                model = format!("{model} via {route}");
            }
            out.push(format!(
                "| {n} | {lane} | {trigger} | {} | {} | {} | {model} | {effect} | {} |",
                dash(role),
                dash(a.get("PRIORITY")),
                dash(&skill),
                a.get("DESCRIPTION").replace('|', "\\|")
            ));
        }
    }
    let invalid: Vec<&str> = confs
        .iter()
        .filter(|(_, a)| a.is_err())
        .map(|(n, _)| n.as_str())
        .collect();
    if !invalid.is_empty() {
        out.push(String::new());
        out.push(format!(
            "Invalid (see `agentctl list`): {}",
            invalid.join(" ")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_call_by_at_wins_and_a_torn_line_is_skipped() {
        let t = concat!(
            r#"{"agent":"j","at":"2026-12-01T10:00:00","exit":0}"#,
            "\n",
            "{torn\n",
            r#"{"agent":"j","at":"2026-12-01T09:00:00","exit":3}"#,
            "\n",
            r#"{"agent":"k","at":"2026-12-01T09:00:00","exit":0,"is_error":true}"#,
            "\n",
            r#"{"agent":"m","at":"2026-12-01T09:00:00","exit":2}"#,
            "\n",
            r#"{"agent":"n","at":"2026-12-01T09:00:00"}"#,
            "\n",
            r#"{"agent":7,"at":"2026-12-01T09:00:00"}"#,
            "\n",
        );
        let c = call_last(t);
        assert_eq!(c["j"], ("2026-12-01T10:00:00".into(), "OK".into()));
        assert_eq!(c["k"].1, "ERROR");
        assert_eq!(c["m"].1, "EXIT 2");
        assert_eq!(c["n"].1, "EXIT ?");
        assert_eq!(c.len(), 4);
    }

    #[test]
    fn an_equal_at_takes_the_later_line() {
        let t = concat!(
            r#"{"agent":"j","at":"2026-12-01T10:00:00","exit":1}"#,
            "\n",
            r#"{"agent":"j","at":"2026-12-01T10:00:00","exit":0}"#,
            "\n",
        );
        assert_eq!(call_last(t)["j"].1, "OK");
    }
}
