//! `agentctl list`: the runners by lane with each one's STATE, LAST and NEXT, the runners hold lead, the
//! lanes another machine's lease runs (read from that holder), and the confs that do not load;
//! `list --md`, the catalog from the confs alone; `list --rows`, what a holder answers a peer.

use super::conf::{self, Agent};
use super::unit;
use super::{fmt_dur, Env};
use crate::runners_hold::{self, Hold};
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
    let Hold::Held { line, res, .. } = runners_hold::runners_held(true) else {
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
fn exit_text(v: Option<&fleet_base::json::Value>) -> String {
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
        let Some(c) = fleet_base::json::parse(line) else {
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
        let err = matches!(c.get("is_error"), Some(fleet_base::json::Value::Bool(true)));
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
    let (text, why) = crate::rotated::text(&crate::calls::path());
    if let Some(why) = why {
        eprintln!(
            "agentctl list: the call log does not read whole, so a call's LAST may be old: {why}"
        );
    }
    call_last(&text)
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
        return match fleet_base::clock::epoch_of(at) {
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
    let (hrc, out) = fleet_base::code_and_out(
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
    let (rc, out) = fleet_base::code_and_out(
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

/// One runner's row of the `list --md` table.
fn md_row(n: &str, a: &Agent) -> String {
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    let (lane, kind, sched, effect, role) = (
        a.get("LANE"),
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
    format!(
        "| {n} | {lane} | {trigger} | {} | {} | {} | {model} | {effect} | {} |",
        dash(role),
        dash(a.get("PRIORITY")),
        dash(&skill),
        a.get("DESCRIPTION").replace('|', "\\|")
    )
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
    for lane in &env.lanes {
        for (n, a) in &confs {
            match a {
                Ok(a) if a.get("LANE") == lane => out.push(md_row(n, a)),
                _ => {}
            }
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

/// Each harness's claude-acct source in harnesses.json (`.harnesses.<h>.source`), read once.
fn harness_sources() -> HashMap<String, String> {
    let config = crate::env_set("XDG_CONFIG_HOME").map_or_else(
        || agent_core::session::home().join(".config"),
        std::path::PathBuf::from,
    );
    let text = std::fs::read_to_string(config.join("agentctl/harnesses.json")).unwrap_or_default();
    let Some(v) = fleet_base::json::parse(&text) else {
        return HashMap::new();
    };
    v.at("harnesses")
        .entries()
        .iter()
        .filter_map(|(h, e)| Some((h.clone(), e.at("source").as_str()?.to_string())))
        .filter(|(_, s)| !s.is_empty())
        .collect()
}

/// What `agentctl-run resolve HARNESS ROLE MODEL ROUTE` says the run takes: one object of seven short
/// fields, or why it could not tell (its exit and stderr), so "could not resolve" reads apart from
/// "nothing set".
fn resolve(
    harness: &str,
    role: &str,
    model: &str,
    route: &str,
) -> Result<fleet_base::json::Value, String> {
    let o = fleet_base::output(
        Command::new("agentctl-run")
            .args(["resolve", harness, role, model, route])
            .stdin(Stdio::null()),
    )
    .map_err(|e| format!("agentctl-run resolve did not start: {e}"))?;
    let rc = o.status.code().unwrap_or(1);
    let err = String::from_utf8_lossy(&o.stderr);
    let err: String = err
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(400)
        .collect();
    let why = |what: String| match err.as_str() {
        "" => what,
        e => format!("{what}: {e}"),
    };
    if rc != 0 {
        return Err(why(format!("agentctl-run resolve exited {rc}")));
    }
    fleet_base::json::parse(&String::from_utf8_lossy(&o.stdout))
        .ok_or_else(|| why("agentctl-run resolve printed no JSON".into()))
}

/// [`resolve`] as `list --json` carries it: the run object, `{}` when resolve failed, and its
/// resolve_error, null when it ran.
fn resolved(
    harness: &str,
    role: &str,
    model: &str,
    route: &str,
) -> (fleet_base::json::Value, fleet_base::json::Value) {
    use fleet_base::json::Value;
    match resolve(harness, role, model, route) {
        Ok(v) => (v, Value::Null),
        Err(e) => (Value::Obj(vec![]), Value::Str(e)),
    }
}

/// One runner's `list --json` object; `{name, invalid: true}` for a conf that does not load.
fn json_row(
    env: &Env,
    n: &str,
    a: &Result<Agent, String>,
    sources: &HashMap<String, String>,
) -> fleet_base::json::Value {
    use fleet_base::json::{str_or_null, Value};
    let Ok(a) = a else {
        return Value::obj(vec![
            ("name", Value::Str(n.into())),
            ("invalid", Value::Bool(true)),
        ]);
    };
    // the raw conf for what the loaded one does not carry, a later line winning as in the shell
    let text = std::fs::read_to_string(env.conf_path(n)).unwrap_or_default();
    let raw = agent_core::conf::kv(
        &text,
        &["ROLE", "ROUTE", "MODEL", "HARNESS", "SOURCE", "DESCRIPTION"],
        &agent_core::session::home().to_string_lossy(),
    );
    let get = |k: &str| raw.get(k).cloned().unwrap_or_default();
    let harness = Some(get("HARNESS"))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "claude".into());
    let mut src = get("SOURCE");
    if src.is_empty() {
        src = sources.get(&harness).cloned().unwrap_or_default();
    }
    if src.is_empty() && harness == "codex" {
        src = "codex".into();
    }
    let (run, resolve_error) = resolved(&harness, &get("ROLE"), &get("MODEL"), &get("ROUTE"));
    let r = |k: &str| run.at(k).clone();
    Value::obj(vec![
        ("name", Value::Str(n.into())),
        // the live switch the unit starts on (settings), not the conf's default line
        ("enabled", Value::Bool(a.get("ENABLED") == "yes")),
        ("role", str_or_null(&get("ROLE"))),
        ("priority", str_or_null(a.get("PRIORITY"))),
        ("harness", Value::Str(harness)),
        ("model", r("model")),
        ("route", r("route")),
        ("source", str_or_null(&src)),
        ("description", Value::Str(get("DESCRIPTION"))),
        ("route_transport", r("route_transport")),
        ("route_model", r("route_model")),
        ("route_key", r("route_key")),
        ("route_payer", r("route_payer")),
        ("role_error", r("role_error")),
        ("resolve_error", resolve_error),
    ])
}

/// `list --json`: one object per runner with what it runs on, for the Costs tab's Consumers (hub-core
/// gateway.rs): enabled, role, priority, harness, description, the claude-acct source it spends from
/// (SOURCE, else its harness's in harnesses.json, else codex for the codex harness), and what
/// `agentctl-run resolve` says the run takes: model, route with its transport, model, key source and
/// payer, role_error when the role does not load, and resolve_error when resolve itself failed.
pub(crate) fn json(env: &Env) -> String {
    let sources = harness_sources();
    let rows = load_all(env)
        .iter()
        .map(|(n, a)| json_row(env, n, a, &sources))
        .collect();
    fleet_base::json::Value::Arr(rows).to_pretty()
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
    fn a_failed_resolve_names_its_exit_and_stderr_and_a_good_one_is_its_object() {
        use fleet_base::test_util::calls::Script;
        let sc = Script::new();
        sc.on("resolve claude writer", 3, "", "route table\nunreadable\n");
        sc.on("resolve claude quiet", 2, "", "");
        sc.on("resolve claude torn", 0, "{torn", "");
        sc.on("resolve claude reader", 0, r#"{"model":"m1"}"#, "");
        assert_eq!(
            resolve("claude", "writer", "", "").unwrap_err(),
            "agentctl-run resolve exited 3: route table unreadable"
        );
        assert_eq!(
            resolve("claude", "quiet", "", "").unwrap_err(),
            "agentctl-run resolve exited 2"
        );
        assert_eq!(
            resolve("claude", "torn", "", "").unwrap_err(),
            "agentctl-run resolve printed no JSON"
        );
        assert_eq!(
            resolve("claude", "reader", "", "")
                .unwrap()
                .at("model")
                .as_str(),
            Some("m1")
        );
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
