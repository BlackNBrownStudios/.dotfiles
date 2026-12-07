//! The reader of `flow.json`, the one list of the work flow's states and arrows (plan
//! lib-caller-sh-69-caller-hand-breezy-prism, ar-7244). The ledger takes three things from it: the states
//! `notes log --steps` replays into, in order, and each ledger stage with the actions it takes (a stage's
//! `ledger`, plus `ledger_other`, the writes that are no arrow), which `notes ingest record` checks a
//! write against. The notes gate takes the `intake` stage's switch from it, its `hold` (`intake_held`).
//! It reads `agent_core::stages::file()`: `$AGENT_FLOW_FILE`, else `~/.config/agentctl/flow.json` (the private
//! overlay). A unit test with no variable set reads the public fixture `tests/fixtures/flow/flow.json`;
//! a test that spawns the binary sets the variable to it. With no readable registry there is nothing to
//! check a write against, so `ingest record` refuses it and `log --steps` fails, each saying why: a
//! missing registry stops the ledger loudly, it never lets an unknown name in.

use std::sync::OnceLock;

/// The registry the ledger reads: states in order and each ledger stage's actions; and each stage's
/// switch, the agent-hold resource its row names (`hold`), which the notes gate reads for `intake`.
#[derive(Debug, PartialEq)]
pub struct Registry {
    states: Vec<&'static str>,
    ledger: Vec<(String, Vec<String>)>,
    holds: Vec<(String, String)>,
}

impl Registry {
    /// The states, in flow order.
    pub fn states(&self) -> &[&'static str] {
        &self.states
    }

    /// The ledger stages, in registry order (the arrows' first, then `ledger_other`).
    pub fn ledger_stages(&self) -> impl Iterator<Item = &str> {
        self.ledger.iter().map(|(s, _)| s.as_str())
    }

    /// The actions ledger stage `stage` takes, or `None` when it is no ledger stage.
    pub fn actions(&self, stage: &str) -> Option<&[String]> {
        self.ledger
            .iter()
            .find(|(s, _)| s == stage)
            .map(|(_, a)| a.as_slice())
    }

    /// The agent-hold resource that switches stage `stage` (its row's `hold`), or `None` when the
    /// registry names no stage of that id or gives it no hold.
    pub fn hold(&self, stage: &str) -> Option<&str> {
        self.holds
            .iter()
            .find(|(s, _)| s == stage)
            .map(|(_, h)| h.as_str())
    }

    /// `Ok` when `action` is one ledger stage `stage` takes, else why not, naming what it does take.
    pub fn check(&self, stage: &str, action: &str) -> Result<(), String> {
        match self.actions(stage) {
            None => Err(format!(
                "`{stage}` is no ledger stage (stages: {})",
                self.ledger_stages().collect::<Vec<_>>().join(", ")
            )),
            Some(a) if a.iter().any(|x| x == action) => Ok(()),
            Some(a) => Err(format!(
                "`{action}` is no action of the {stage} stage (it takes: {})",
                a.join(", ")
            )),
        }
    }

    /// The fixture's registry.
    #[cfg(test)]
    pub fn fixture() -> Registry {
        parse(FIXTURE).expect("the fixture parses")
    }
}

/// The states the replay names itself (`steps.rs`: lines enter `inbox`, rows `backlog`, a reap is a
/// `running` problem, `done` ends the chain), so a registry without one, or with `done` not last, is refused.
const NAMED: [&str; 4] = ["inbox", "backlog", "running", "done"];

#[cfg(test)]
const FIXTURE: &str = include_str!("../../../../tests/fixtures/flow/flow.json");

/// The registry `text` holds. The state names are leaked once, so a step's name is `&'static str`
/// as the replay's rows need; a process reads one registry.
pub fn parse(text: &str) -> Result<Registry, String> {
    let doc: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let strs = |v: &serde_json::Value, what: &str| -> Result<Vec<String>, String> {
        v.as_array()
            .ok_or_else(|| format!("{what} is not a list"))?
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("{what} holds a non-string"))
            })
            .collect()
    };
    let states = doc["states"]
        .as_array()
        .filter(|s| !s.is_empty())
        .ok_or("states is not a non-empty list")?
        .iter()
        .map(|s| {
            s["id"]
                .as_str()
                .map(|id| &*Box::leak(id.to_string().into_boxed_str()))
                .ok_or_else(|| "a state has no id".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(m) = NAMED.iter().find(|n| !states.contains(n)) {
        return Err(format!("states lacks `{m}`, which the replay names"));
    }
    if states.last() != Some(&"done") {
        return Err("`done` is not the last state".into());
    }
    let arrows = doc["arrows"].as_array().ok_or("arrows is not a list")?;
    let holds = arrows
        .iter()
        .filter_map(|s| match (s["id"].as_str(), s["hold"].as_str()) {
            (Some(id), Some(h)) if !h.is_empty() => Some((id.to_string(), h.to_string())),
            _ => None,
        })
        .collect();
    let rows = arrows.iter().map(|s| &s["ledger"]).chain(
        doc["ledger_other"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    );
    let mut ledger = vec![];
    for l in rows {
        let stage = l["stage"].as_str().ok_or("a ledger has no stage")?;
        ledger.push((stage.to_string(), strs(&l["actions"], stage)?));
    }
    Ok(Registry {
        states,
        ledger,
        holds,
    })
}

/// The registry every reader uses, loaded once, or why it could not be read.
pub fn registry() -> Result<&'static Registry, &'static str> {
    static REG: OnceLock<Result<Registry, String>> = OnceLock::new();
    REG.get_or_init(|| {
        #[cfg(test)]
        if std::env::var_os("AGENT_FLOW_FILE").is_none() {
            return Ok(Registry::fixture());
        }
        let f = agent_core::stages::file();
        std::fs::read_to_string(&f)
            .map_err(|e| e.to_string())
            .and_then(|t| parse(&t))
            .map_err(|e| format!("the stage registry {} is unreadable ({e}): the overlay's .config/agentctl/flow.json", f.display()))
    })
    .as_ref()
    .map_err(String::as_str)
}

/// `Ok` when the registry names `action` under ledger stage `stage`, else why not: `notes ingest record`
/// refuses such a write on stderr and exit 2, never appending it under a name no reader knows.
pub fn check_write(stage: &str, action: &str) -> Result<(), String> {
    registry()
        .map_err(str::to_string)
        .and_then(|r| r.check(stage, action))
}

/// The `intake` stage's switch: its hold (the resource flow.json names, `agent-hold set intake`) closes
/// every board to new agent rows at once, the fleet-wide form of `#intake/paused` (`gate.rs`). `Some` is
/// the hold's line (`held: intake since <t> by <who>: <reason>`), `None` an open intake. Read once a
/// process, as the cap is; `agent-hold check --no-caller` so a session's own grant opens nothing. A
/// registry, hold or check that cannot be read is an error, never a default. A unit test reads it open.
pub fn intake_held() -> anyhow::Result<Option<String>> {
    static HELD: OnceLock<Option<String>> = OnceLock::new();
    if let Some(h) = HELD.get() {
        return Ok(h.clone());
    }
    #[cfg(test)]
    let held = None;
    #[cfg(not(test))]
    let held = {
        let reg = registry().map_err(|e| anyhow::anyhow!("{e}"))?;
        let res = reg.hold("intake").ok_or_else(|| {
            anyhow::anyhow!("the stage registry names no hold for the intake stage")
        })?;
        let out = std::process::Command::new("agent-hold")
            .args(["check", res, "--no-caller"])
            .output()
            .map_err(|e| anyhow::anyhow!("cannot run `agent-hold check {res}` (is ~/.local/bin/agent-hold on PATH?): {e}"))?;
        match out.status.code() {
            Some(0) => None,
            Some(1) => {
                let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
                Some(if line.is_empty() {
                    format!("held: {res}")
                } else {
                    line
                })
            }
            _ => anyhow::bail!(
                "`agent-hold check {res}` failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        }
    };
    Ok(HELD.get_or_init(|| held).clone())
}

/// The runner that files the outbox's automated lines, whose switch [`triage_off`] reads.
const TRIAGE_RUNNER: &str = "inbox-triage";

/// Whether inbox-triage is switched off (`agentctl enabled inbox-triage` exits 1), so nothing files an
/// outbox line: an automated add then files its row itself (`Writer::self_files`). Any other answer, an
/// agentctl that cannot run included, reads it on: the outbox is the intake path, and this only turns a
/// row aside while nobody reads it (ar-7321). Read once a process. A unit test reads it on.
pub fn triage_off() -> bool {
    static OFF: OnceLock<bool> = OnceLock::new();
    *OFF.get_or_init(|| {
        if cfg!(test) {
            return false;
        }
        std::process::Command::new("agentctl")
            .args(["enabled", TRIAGE_RUNNER])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.code() == Some(1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_of_every_ledger_stage_checks_and_an_unknown_one_is_refused_by_name() {
        let r = Registry::fixture();
        let stages: Vec<&str> = r.ledger_stages().collect();
        assert_eq!(stages, ["intake", "promote", "dispatch", "land", "queue"]);
        for s in &stages {
            for a in r.actions(s).unwrap() {
                assert_eq!(r.check(s, a), Ok(()), "{s} {a}");
            }
        }
        let e = r.check("dispatch", "promoted").unwrap_err();
        assert!(
            e.contains("no action of the dispatch stage") && e.contains("requeued"),
            "{e}"
        );
        let e = r.check("settle", "settled").unwrap_err();
        assert!(e.contains("no ledger stage") && e.contains("land"), "{e}");
    }

    #[test]
    fn the_writes_the_old_lists_refused_are_taken_under_their_stage() {
        let r = Registry::fixture();
        for (s, a) in [
            ("dispatch", "requeued"),
            ("dispatch", "rerun"),
            ("promote", "promoted"),
            ("promote", "held"),
            ("land", "settled"),
        ] {
            assert_eq!(r.check(s, a), Ok(()), "{s} {a}");
        }
    }

    #[test]
    fn a_dispatch_gate_holding_work_back_is_a_registered_skipped_step() {
        assert_eq!(Registry::fixture().check("dispatch", "skipped"), Ok(()));
    }

    #[test]
    fn each_stage_names_its_hold_and_an_unknown_stage_has_none() {
        let r = Registry::fixture();
        for s in ["intake", "promote", "dispatch", "land"] {
            assert_eq!(r.hold(s), Some(s), "{s}");
        }
        assert_eq!(r.hold("settle"), None);
    }

    #[test]
    fn states_come_in_flow_order() {
        assert_eq!(
            Registry::fixture().states(),
            ["inbox", "backlog", "queued", "running", "review", "waiting", "done"]
        );
    }

    #[test]
    fn a_registry_that_is_not_json_or_lacks_a_state_the_replay_names_is_an_error() {
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"states":[],"arrows":[]}"#).is_err());
        let st = r#"[{"id":"inbox"},{"id":"backlog"},{"id":"running"},{"id":"done"}]"#;
        let doc = |states: &str, actions: &str| {
            format!(
                r#"{{"states":{states},"arrows":[{{"ledger":{{"stage":"x","actions":{actions}}}}}]}}"#
            )
        };
        assert!(parse(&doc(st, "[1]")).is_err());
        let e = parse(&doc(
            r#"[{"id":"inbox"},{"id":"backlog"},{"id":"done"}]"#,
            r#"["y"]"#,
        ))
        .unwrap_err();
        assert!(e.contains("`running`"), "{e}");
        let e = parse(&doc(
            r#"[{"id":"inbox"},{"id":"backlog"},{"id":"done"},{"id":"running"}]"#,
            r#"["y"]"#,
        ))
        .unwrap_err();
        assert!(e.contains("last"), "{e}");
        let r = parse(&doc(st, r#"["y"]"#)).unwrap();
        assert_eq!(
            (r.states(), r.check("x", "y")),
            (&["inbox", "backlog", "running", "done"][..], Ok(()))
        );
    }
}
