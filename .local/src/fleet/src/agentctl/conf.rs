//! A runner's conf, read and checked: `agent-core agentctl conf NAME` prints its normalized `KEY=value`
//! lines, or the one reason it is invalid on stderr and exits 1. Every verb reads a conf through [`load`].
//!
//! The conf is read with no shell ([`agent_core::conf::read`]): a line that is a command, or a value only
//! a shell could evaluate (`$(...)`, a variable nothing sets), makes the conf invalid, never a value
//! guessed. A key the conf does not set is never the caller's: Sentinel exports its own AUTOSTART=yes,
//! which made every KIND=call conf read invalid when bash sourced the conf.

use super::Env;
use std::collections::HashMap;

/// Each timer fires up to this long after its OnCalendar time, at an offset fixed per timer
/// (FixedRandomDelay), so a runner keeps a steady cadence. Without it every runner on :00 and :30
/// started in the same second: on 2026-11-02 that was 12 start failures at load 28. Kept well under
/// the half hour between nightly-measure (02:30) and dream (03:00), so the order holds. A conf sets
/// RANDOM_DELAY=0 when its start time is a promise to the human.
const RANDOM_DELAY: &str = "5min";

/// The hard wall-clock cap on one run of a oneshot (RuntimeMaxSec in its drop-in): systemd kills a run
/// past it, so a hung one cannot hold its slot, and its timer the next run, forever. It sits above the
/// longest legitimate runner; a conf sets MAX_RUNTIME for a tighter cap or infinity for none.
const MAX_RUNTIME: &str = "4h";

/// The printed keys, in the order the bash printed them (a reader takes the first line of a key).
const OUT: [&str; 24] = [
    "NAME",
    "KIND",
    "COMMAND",
    "LANE",
    "DESCRIPTION",
    "SCHEDULE",
    "AUTOSTART",
    "ENABLED",
    "CRITICAL",
    "HOLD_SELF",
    "RANDOM_DELAY",
    "RESTART",
    "START_LIMIT",
    "MAX_RUNTIME",
    "SCOPE",
    "LEASE",
    "INBOX",
    "EFFECT",
    "ROLE",
    "MODEL",
    "ROUTE",
    "PRIORITY",
    "SKILL",
    "SKILL_FOUND",
];

/// Whether `k` is a key a conf sets (every printed one but SKILL_FOUND, which the loader works out);
/// none of them comes from the caller's environment.
fn is_key(k: &str) -> bool {
    k != "SKILL_FOUND" && OUT.contains(&k)
}

/// A conf that loaded: every key of `OUT`, defaults filled.
pub(crate) struct Agent {
    vals: HashMap<&'static str, String>,
}

impl Agent {
    /// KEY's value; empty for one it does not print.
    pub(crate) fn get(&self, k: &str) -> &str {
        self.vals.get(k).map_or("", String::as_str)
    }

    /// The `KEY=value` lines, in `OUT` order.
    pub(crate) fn lines(&self) -> Vec<String> {
        OUT.iter().map(|k| format!("{k}={}", self.get(k))).collect()
    }
}

/// `invalid K=V (a|b)` unless V is one of `ok`.
fn one_of(k: &str, v: &str, ok: &[&str]) -> Result<(), String> {
    if ok.contains(&v) {
        Ok(())
    } else {
        Err(format!("invalid {k}={v} ({})", ok.join("|")))
    }
}

/// `^[0-9]+(s|min|h)?$`: a systemd span for RandomizedDelaySec.
fn delay_ok(v: &str) -> bool {
    let n = ["min", "s", "h"]
        .iter()
        .find_map(|u| v.strip_suffix(u))
        .unwrap_or(v);
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
}

/// `^([1-9][0-9]*(s|sec|m|min|h|hr|d)?|infinity)$`: a RuntimeMaxSec.
fn runtime_ok(v: &str) -> bool {
    if v == "infinity" {
        return true;
    }
    let n = ["sec", "min", "hr", "s", "m", "h", "d"]
        .iter()
        .find_map(|u| v.strip_suffix(u))
        .unwrap_or(v);
    n.bytes().next().is_some_and(|b| (b'1'..=b'9').contains(&b))
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]*(:[A-Za-z0-9][A-Za-z0-9_-]*)?$`: a skill or `ns:command` name.
fn skill_name_ok(s: &str) -> bool {
    let part = |p: &str| {
        p.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    let mut it = s.splitn(2, ':');
    it.next().is_some_and(part) && it.next().is_none_or(part)
}

/// Whether SKILL names an existing skill or command.
fn skill_resolves(env: &Env, skill: &str) -> bool {
    skill_name_ok(skill)
        && (env.skills_dir.join(skill).join("SKILL.md").is_file()
            || env
                .commands_dir
                .join(format!("{}.md", skill.replace(':', "/")))
                .is_file())
}

/// Runner NAME's conf, checked; Err is the one line that says why it is invalid.
pub(crate) fn load(env: &Env, name: &str) -> Result<Agent, String> {
    let path = env.conf_path(name);
    if !path.is_file() {
        return Err(format!("no such agent: {name}"));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let lanes = env.lanes.join(" ");
    check(
        name,
        &text,
        &|k| (!is_key(k)).then(|| std::env::var(k).ok()).flatten(),
        &Ctx {
            lanes: &env.lanes,
            lanes_text: if lanes.is_empty() {
                format!(
                    "no lanes.tsv rows with lane yes at {}",
                    env.lanes_file.display()
                )
            } else {
                lanes
            },
            enabled: env
                .settings
                .override_of(&format!("runner.{name}.ENABLED"))
                .map(|o| o.filter(|o| !o.is_empty())),
            inbox: env.state_dir.join(name).display().to_string(),
            skill_found: &|s| skill_resolves(env, s),
        },
    )
}

/// What `check` reads beside the conf text.
struct Ctx<'a> {
    lanes: &'a [String],
    lanes_text: String,
    /// A live override of runner.NAME.ENABLED; Err for a malformed override row, which makes the conf
    /// invalid rather than a runner that quietly keeps its conf's value.
    enabled: Result<Option<String>, String>,
    /// INBOX's default, the runner's state dir.
    inbox: String,
    skill_found: &'a dyn Fn(&str) -> bool,
}

/// The keys a conf set to a value, none empty.
struct Set(HashMap<&'static str, String>);

impl Set {
    fn get(&self, k: &str) -> Option<String> {
        self.0.get(k).cloned()
    }

    /// K's value, or `K: msg` as the reason the conf is invalid.
    fn need(&self, k: &str, msg: &str) -> Result<String, String> {
        self.get(k).ok_or_else(|| format!("{k}: {msg}"))
    }

    fn or(&self, k: &str, d: &str) -> String {
        self.get(k).unwrap_or_else(|| d.to_string())
    }
}

/// The checked values by key, as `check`'s steps fill them.
type Vals = HashMap<&'static str, String>;

/// The loader's rules over a conf's text, in the order the bash checked them.
fn check(
    name: &str,
    text: &str,
    var: &dyn Fn(&str) -> Option<String>,
    cx: &Ctx,
) -> Result<Agent, String> {
    let s = parse(text, var)?;
    let mut v = Vals::new();
    identity(name, &s, cx, &mut v)?;
    guards(&s, cx, &mut v)?;
    timing(&s, &mut v)?;
    // SKILL is an owner link, not a prompt: one that resolves to nothing reads SKILL_FOUND=no (list
    // shows it, fleet-triage counts it) and never makes the conf invalid.
    let skill = s.or("SKILL", "");
    let found = if skill.is_empty() {
        "-"
    } else if (cx.skill_found)(&skill) {
        "yes"
    } else {
        "no"
    };
    v.insert("SKILL", skill);
    v.insert("SKILL_FOUND", found.to_string());
    for k in ["SCHEDULE", "MODEL", "ROUTE"] {
        v.insert(k, s.or(k, ""));
    }
    v.insert("AUTOSTART", s.or("AUTOSTART", "no"));
    v.insert("INBOX", s.or("INBOX", &cx.inbox));
    Ok(Agent { vals: v })
}

/// The keys the conf text sets; Err for a command line or a value only a shell could read.
fn parse(text: &str, var: &dyn Fn(&str) -> Option<String>) -> Result<Set, String> {
    let c = agent_core::conf::read(text, var);
    if let Some(n) = c.command {
        return Err(format!(
            "line {n} is a command, not KEY=value: agentctl reads a conf without a shell"
        ));
    }
    let mut set = HashMap::new();
    for a in c.set {
        let Some(k) = OUT.iter().find(|k| **k == a.key && is_key(k)) else {
            continue;
        };
        if let Some(why) = a.unread {
            return Err(format!(
                "{k} is not a value agentctl can read without a shell ({why})"
            ));
        }
        set.insert(*k, a.value);
    }
    set.retain(|_, v| !v.is_empty());
    Ok(Set(set))
}

/// NAME, KIND, COMMAND, LANE, DESCRIPTION and EFFECT.
fn identity(name: &str, s: &Set, cx: &Ctx, v: &mut Vals) -> Result<(), String> {
    let nm = s.need("NAME", "missing NAME")?;
    let kind = s.need("KIND", "missing KIND")?;
    // KIND=call is a model call another script makes (a judge): its caller starts it through
    // `agentctl-run --agent <name>`, so it has no COMMAND, unit or timer.
    let command = match kind.as_str() {
        "oneshot" | "persistent" => s.need("COMMAND", "missing COMMAND")?,
        "call" => {
            if s.get("SCHEDULE").is_some() || s.or("AUTOSTART", "no") != "no" {
                return Err("KIND=call is started by its caller: no SCHEDULE or AUTOSTART".into());
            }
            s.need("ROLE", "missing ROLE (KIND=call)")?;
            format!("agentctl-run --agent {nm}")
        }
        _ => return Err(format!("invalid KIND={kind} (oneshot|persistent|call)")),
    };
    if nm != name {
        return Err(format!("NAME={nm} does not match filename {name}"));
    }
    let lane = s.need("LANE", &format!("missing LANE ({})", cx.lanes_text))?;
    if !cx.lanes.contains(&lane) {
        return Err(format!("invalid LANE={lane} ({})", cx.lanes_text));
    }
    let description = s.need(
        "DESCRIPTION",
        "missing DESCRIPTION (one line: what it is for)",
    )?;
    // What a run may change on its own: none (runs no model), draft (a report for the human), shadow
    // (a verdict nothing acts on yet), acts (model output changes state).
    let effect = s.need("EFFECT", "missing EFFECT (none|draft|shadow|acts)")?;
    one_of("EFFECT", &effect, &["none", "draft", "shadow", "acts"])?;
    v.extend([
        ("NAME", nm),
        ("KIND", kind),
        ("COMMAND", command),
        ("LANE", lane),
        ("DESCRIPTION", description),
        ("EFFECT", effect),
    ]);
    Ok(())
}

/// ROLE, PRIORITY, ENABLED, CRITICAL and HOLD_SELF: what decides whether and when a runner may start.
fn guards(s: &Set, cx: &Ctx, v: &mut Vals) -> Result<(), String> {
    // How much a runner that launches a model matters when money is short: must unless it says low. A
    // conf with no ROLE launches no model, so nothing reads one there.
    let role = s.or("ROLE", "");
    let priority = if role.is_empty() {
        if let Some(p) = s.get("PRIORITY") {
            return Err(format!(
                "invalid PRIORITY={p} on a conf with no ROLE (it launches no model, so nothing reads it)"
            ));
        }
        String::new()
    } else {
        let p = s.or("PRIORITY", "must");
        one_of("PRIORITY", &p, &["must", "low"])?;
        p
    };
    let enabled = cx
        .enabled
        .clone()?
        .unwrap_or_else(|| s.or("ENABLED", "yes"));
    one_of("ENABLED", &enabled, &["yes", "no"])?;
    // CRITICAL=yes starts even while a runners hold is set: infra the machine needs whatever the fleet
    // is doing. The holds are how model work is stopped, so only a runner that runs no model may.
    let critical = s.or("CRITICAL", "no");
    one_of("CRITICAL", &critical, &["yes", "no"])?;
    if critical != "no" && v["EFFECT"] != "none" {
        return Err(format!(
            "CRITICAL=yes needs EFFECT=none, not {}: the runners holds must stop model work",
            v["EFFECT"]
        ));
    }
    // HOLD_SELF=yes starts through a runners hold and reads the hold itself: fleet-dispatch's alone,
    // whose pass under it only settles the sessions the pause ended (ar-11644).
    let hold_self = s.or("HOLD_SELF", "no");
    one_of("HOLD_SELF", &hold_self, &["yes", "no"])?;
    if hold_self != "no" && v["NAME"] != "fleet-dispatch" {
        return Err(format!(
            "HOLD_SELF=yes is fleet-dispatch's alone, not {}: the runners holds must stop every other runner",
            v["NAME"]
        ));
    }
    v.extend([
        ("ROLE", role),
        ("PRIORITY", priority),
        ("ENABLED", enabled),
        ("CRITICAL", critical),
        ("HOLD_SELF", hold_self),
    ]);
    Ok(())
}

/// RANDOM_DELAY, RESTART, START_LIMIT, MAX_RUNTIME, SCOPE and LEASE: how and where its unit runs.
fn timing(s: &Set, v: &mut Vals) -> Result<(), String> {
    let delay = s.or("RANDOM_DELAY", RANDOM_DELAY);
    if !delay_ok(&delay) {
        return Err(format!(
            "invalid RANDOM_DELAY={delay} (a span like 5min, or 0)"
        ));
    }
    let restart = s.or("RESTART", "no");
    one_of("RESTART", &restart, &["no", "on-abnormal"])?;
    // An event runner fires as often as its event does, which the template's start limit would refuse.
    let start_limit = s.or("START_LIMIT", "on");
    one_of("START_LIMIT", &start_limit, &["on", "off"])?;
    // A persistent runner ignores MAX_RUNTIME, so only a oneshot's is checked.
    let max_runtime = s.or("MAX_RUNTIME", MAX_RUNTIME);
    if v["KIND"] == "oneshot" && !runtime_ok(&max_runtime) {
        return Err(format!(
            "invalid MAX_RUNTIME={max_runtime} (a span like 15min or 4h, or infinity)"
        ));
    }
    // singleton on the one machine that holds its lease (fleet, or tools), every-node on each.
    let scope = s.or("SCOPE", "singleton");
    one_of("SCOPE", &scope, &["singleton", "every-node"])?;
    let lease = s.or("LEASE", "fleet");
    one_of("LEASE", &lease, &["fleet", "tools"])?;
    v.extend([
        ("RANDOM_DELAY", delay),
        ("RESTART", restart),
        ("START_LIMIT", start_limit),
        ("MAX_RUNTIME", max_runtime),
        ("SCOPE", scope),
        ("LEASE", lease),
    ]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "NAME=a\nKIND=oneshot\nCOMMAND=true\nLANE=deliver\nDESCRIPTION=\"it does a\"\nEFFECT=none\n";

    fn run(text: &str) -> Result<Agent, String> {
        let lanes = ["deliver".to_string(), "observe".to_string()];
        check(
            "a",
            text,
            &|k| (k == "HOME").then(|| "/h".into()),
            &Ctx {
                lanes: &lanes,
                lanes_text: lanes.join(" "),
                enabled: Ok(None),
                inbox: "/s/a".into(),
                skill_found: &|s| s == "real",
            },
        )
    }

    fn err(extra: &str) -> String {
        run(&format!("{BASE}{extra}")).err().unwrap_or_default()
    }

    #[test]
    fn a_full_conf_prints_every_key_with_its_defaults() {
        let a = run(BASE).unwrap();
        assert_eq!(
            a.lines(),
            [
                "NAME=a",
                "KIND=oneshot",
                "COMMAND=true",
                "LANE=deliver",
                "DESCRIPTION=it does a",
                "SCHEDULE=",
                "AUTOSTART=no",
                "ENABLED=yes",
                "CRITICAL=no",
                "HOLD_SELF=no",
                "RANDOM_DELAY=5min",
                "RESTART=no",
                "START_LIMIT=on",
                "MAX_RUNTIME=4h",
                "SCOPE=singleton",
                "LEASE=fleet",
                "INBOX=/s/a",
                "EFFECT=none",
                "ROLE=",
                "MODEL=",
                "ROUTE=",
                "PRIORITY=",
                "SKILL=",
                "SKILL_FOUND=-",
            ]
        );
    }

    #[test]
    fn the_first_missing_key_is_the_reason_in_the_bash_order() {
        assert_eq!(run("").err().unwrap(), "NAME: missing NAME");
        assert_eq!(run("NAME=a\n").err().unwrap(), "KIND: missing KIND");
        assert_eq!(
            run("NAME=a\nKIND=oneshot\n").err().unwrap(),
            "COMMAND: missing COMMAND"
        );
        assert_eq!(
            run("NAME=a\nKIND=x\n").err().unwrap(),
            "invalid KIND=x (oneshot|persistent|call)"
        );
        assert_eq!(
            run("NAME=b\nKIND=oneshot\nCOMMAND=t\n").err().unwrap(),
            "NAME=b does not match filename a"
        );
        assert_eq!(
            run("NAME=a\nKIND=oneshot\nCOMMAND=t\nLANE=\n")
                .err()
                .unwrap(),
            "LANE: missing LANE (deliver observe)"
        );
        assert_eq!(
            run("NAME=a\nKIND=oneshot\nCOMMAND=t\nLANE=misc\n")
                .err()
                .unwrap(),
            "invalid LANE=misc (deliver observe)"
        );
    }

    #[test]
    fn each_enum_names_its_values() {
        assert_eq!(
            err("EFFECT=maybe\n"),
            "invalid EFFECT=maybe (none|draft|shadow|acts)"
        );
        assert_eq!(err("ENABLED=maybe\n"), "invalid ENABLED=maybe (yes|no)");
        assert_eq!(err("CRITICAL=maybe\n"), "invalid CRITICAL=maybe (yes|no)");
        assert_eq!(
            err("RESTART=always\n"),
            "invalid RESTART=always (no|on-abnormal)"
        );
        assert_eq!(
            err("START_LIMIT=bogus\n"),
            "invalid START_LIMIT=bogus (on|off)"
        );
        assert_eq!(
            err("SCOPE=all\n"),
            "invalid SCOPE=all (singleton|every-node)"
        );
        assert_eq!(
            err("RANDOM_DELAY=soon\n"),
            "invalid RANDOM_DELAY=soon (a span like 5min, or 0)"
        );
        assert_eq!(
            err("MAX_RUNTIME=soon\n"),
            "invalid MAX_RUNTIME=soon (a span like 15min or 4h, or infinity)"
        );
    }

    #[test]
    fn priority_needs_a_role_and_defaults_to_must_with_one() {
        assert_eq!(
            err("PRIORITY=low\n"),
            "invalid PRIORITY=low on a conf with no ROLE (it launches no model, so nothing reads it)"
        );
        assert_eq!(
            err("ROLE=r\nPRIORITY=high\n"),
            "invalid PRIORITY=high (must|low)"
        );
        assert_eq!(
            run(&format!("{BASE}ROLE=r\n")).unwrap().get("PRIORITY"),
            "must"
        );
    }

    #[test]
    fn critical_and_hold_self_keep_the_holds_on_model_work() {
        assert_eq!(
            run(&BASE.replace("EFFECT=none", "EFFECT=acts\nCRITICAL=yes"))
                .err()
                .unwrap(),
            "CRITICAL=yes needs EFFECT=none, not acts: the runners holds must stop model work"
        );
        assert_eq!(
            err("HOLD_SELF=yes\n"),
            "HOLD_SELF=yes is fleet-dispatch's alone, not a: the runners holds must stop every other runner"
        );
    }

    #[test]
    fn a_call_has_no_schedule_and_runs_through_agentctl_run() {
        let call = "NAME=a\nKIND=call\nLANE=deliver\nDESCRIPTION=d\nEFFECT=shadow\n";
        assert_eq!(run(call).err().unwrap(), "ROLE: missing ROLE (KIND=call)");
        assert_eq!(
            run(&format!("{call}AUTOSTART=yes\nROLE=r\n"))
                .err()
                .unwrap(),
            "KIND=call is started by its caller: no SCHEDULE or AUTOSTART"
        );
        assert_eq!(
            run(&format!("{call}ROLE=r\n")).unwrap().get("COMMAND"),
            "agentctl-run --agent a"
        );
    }

    #[test]
    fn spans_follow_the_systemd_forms_the_bash_regex_took() {
        for ok in ["0", "5min", "30s", "2h"] {
            assert!(delay_ok(ok), "{ok}");
        }
        for bad in ["", "min", "5m", "soon", "5 min"] {
            assert!(!delay_ok(bad), "{bad}");
        }
        for ok in ["15min", "4h", "90", "1sec", "2hr", "3d", "5m", "infinity"] {
            assert!(runtime_ok(ok), "{ok}");
        }
        for bad in ["0", "05min", "soon", "h", "4ms"] {
            assert!(!runtime_ok(bad), "{bad}");
        }
        // a persistent runner's MAX_RUNTIME is not read, so not checked
        assert!(run(&BASE
            .replace("oneshot", "persistent")
            .replace("EFFECT", "MAX_RUNTIME=x\nEFFECT"))
        .is_ok());
    }

    #[test]
    fn a_skill_that_resolves_to_nothing_is_reported_not_invalid() {
        assert_eq!(
            run(&format!("{BASE}SKILL=real\n"))
                .unwrap()
                .get("SKILL_FOUND"),
            "yes"
        );
        assert_eq!(
            run(&format!("{BASE}SKILL=gone\n"))
                .unwrap()
                .get("SKILL_FOUND"),
            "no"
        );
        assert!(skill_name_ok("ns:cmd") && skill_name_ok("a_b-c"));
        assert!(
            !skill_name_ok("-a")
                && !skill_name_ok("a:b:c")
                && !skill_name_ok("a/b")
                && !skill_name_ok("a:")
        );
    }

    #[test]
    fn a_conf_only_a_shell_reads_is_invalid_and_a_later_line_wins() {
        assert_eq!(
            err("if true; then KIND=persistent; fi\n"),
            "line 7 is a command, not KEY=value: agentctl reads a conf without a shell"
        );
        assert!(err("MODEL=$(pick)\n").starts_with("MODEL is not a value agentctl can read"));
        let a = run(&format!("{BASE}EFFECT=acts\nINBOX=$HOME/in\n")).unwrap();
        assert_eq!((a.get("EFFECT"), a.get("INBOX")), ("acts", "/h/in"));
    }

    #[test]
    fn a_live_override_wins_over_the_conf_and_a_malformed_one_is_the_reason() {
        let lanes = ["deliver".to_string()];
        let with = |enabled| {
            check(
                "a",
                &format!("{BASE}ENABLED=yes\n"),
                &|_| None,
                &Ctx {
                    lanes: &lanes,
                    lanes_text: String::new(),
                    enabled,
                    inbox: String::new(),
                    skill_found: &|_| false,
                },
            )
        };
        assert_eq!(with(Ok(Some("no".into()))).unwrap().get("ENABLED"), "no");
        assert_eq!(with(Ok(None)).unwrap().get("ENABLED"), "yes");
        assert_eq!(with(Err("bad row".into())).err().unwrap(), "bad row");
    }
}
