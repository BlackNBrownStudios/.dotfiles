//! stage-hold.sh in Rust: whether a pipeline stage's agent-hold switch is set, read from the factory
//! definition's arrows, and the one dispatch hold a dispatch pass and an agent-queue add both read. It
//! sits below both (fleet-dispatch is layer 2, agent-queue layer 1; `.config/shape-grow/coupling.conf`),
//! so neither keeps a copy.

use std::process::{Command, Stdio};

/// The factory definition's directory ([`agent_core::factory::dir`]), or a held script's `AGENT_FACTORY_DIR`.
pub fn definition_dir() -> std::path::PathBuf {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(held) = fleet_base::test_util::calls::var("AGENT_FACTORY_DIR") {
        return held.into();
    }
    agent_core::factory::dir()
}

/// The pipeline's arrows with an agent-hold resource, as (stage, resource); None while the
/// factory definition does not load.
pub fn stages() -> Option<Vec<(String, String)>> {
    let reg = agent_core::stages::read_at(&definition_dir()).ok()?;
    Some(
        reg.arrows
            .into_iter()
            .filter(|a| !a.hold.is_empty())
            .map(|a| (a.id, a.hold))
            .collect(),
    )
}

/// The agent-hold a stage's switch is asked of: the one on PATH.
pub const HOLD_BIN: &str = "agent-hold";

/// STAGE's hold line while it is held, read by BIN with FLAGS (`--for <name>...`, the names a grant knows the caller by).
pub fn stage_line(bin: &str, stage: &str, flags: &[&str]) -> Option<String> {
    let all = stages().unwrap_or_default();
    let res = all.iter().find(|(id, _)| id == stage);
    stage_held(bin, stage, res.map(|(_, r)| r.as_str()), flags)
}

/// stage-hold.sh `stage_held`: the stage's hold line while it is held (a registry that names no hold for
/// it, or an agent-hold that cannot answer, reads as held), None while it is free.
pub fn stage_held(bin: &str, stage: &str, res: Option<&str>, flags: &[&str]) -> Option<String> {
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

/// The `by <who>: <reason>` of a hold line `held: <resource> since <time> <who>`, empty for a line of
/// another shape.
fn hold_who(out: &str) -> &str {
    let line = out.lines().next().unwrap_or_default();
    line.strip_prefix("held: ")
        .and_then(|r| r.split_once(' '))
        .and_then(|(_, r)| r.strip_prefix("since "))
        .and_then(|r| r.split_once(' '))
        .map_or("", |(_, who)| who)
}

/// One property of a user unit, empty when systemd does not answer.
fn unit_property(unit: &str, name: &str) -> String {
    let out = fleet_base::output(
        Command::new("systemctl")
            .args(["--user", "show", unit, "-p", name, "--value"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    out.map_or_else(
        |_| String::new(),
        |o| {
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string()
        },
    )
}

/// Why no start may happen now, or nothing: the one dispatch hold a pass and an add both read
/// (agent-queue's dispatch_held), so an add never starts what a pass would refuse (ar-12399). The
/// dispatch stage's hold, asked of the agent-hold at `bin` with `flags` (`--no-caller` from an add,
/// whose session does not exist yet; none from a pass, which reads it as `held` does), names who set it and why, which the Stopped line shows. A restore walk
/// (fleet-restore.service, a oneshot: activating until it exits, or a start of it queued) is reopening
/// sessions: like a hold, nothing else matters until it ends. It is read from systemd, so a walk that
/// dies holds nothing. session-snapshot up releases its dispatch hold once it hands the walk over, so
/// the two keep this order. For a `review` (a validate item) the stage's hold alone is none: its verdict is
/// what lets a built PR land. A runners hold beside it, as session-snapshot down sets, still keeps the review,
/// and so does a switch that cannot be read.
pub fn dispatch_hold(bin: &str, flags: &[&str], review: bool) -> String {
    let past = |held: &str| review && was_read(held) && !runners_held(bin);
    if let Some(held) = stage_line(bin, "dispatch", flags).filter(|h| !past(h)) {
        let who = hold_who(&held);
        let sp = if who.is_empty() { "" } else { " " };
        return format!("held (agent-hold dispatch){sp}{who}");
    }
    let restore = |name| unit_property("fleet-restore.service", name);
    if restore("ActiveState") == "activating" || !restore("Job").is_empty() {
        return "a restore walk is reopening sessions (fleet-restore.service; systemctl --user stop fleet-restore.service ends it)".to_string();
    }
    String::new()
}

/// Whether a hold line is a hold someone set, not [`stage_held`]'s `since -` line for a switch it could not read.
fn was_read(held: &str) -> bool {
    !held.contains(" since - by ")
}

/// The agent-hold resources that stop oneshot runner starts (.local/lib/runners-hold.sh): `runners`
/// for every machine, `runners.<host>` for this one.
pub fn runner_holds() -> [String; 2] {
    [
        "runners".into(),
        format!("runners.{}", crate::hosts::short_name()),
    ]
}

/// Whether a runners hold is set for this machine; an agent-hold that cannot answer reads as held.
fn runners_held(bin: &str) -> bool {
    runner_holds()
        .iter()
        .any(|r| stage_held(bin, r, Some(r), &["--no-caller"]).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_line_gives_who_and_why() {
        assert_eq!(
            hold_who("held: dispatch since 2026-12-22T01:00:00-0800 by hub: load\nmore"),
            "by hub: load"
        );
        assert_eq!(hold_who("something else"), "");
    }

    #[test]
    fn a_stage_with_no_hold_in_the_registry_reads_as_held_with_why() {
        let l = stage_held(HOLD_BIN, "registry", None, &[]).unwrap();
        assert!(
            l.starts_with("held: registry since - by stage-registry: "),
            "{l}"
        );
        assert!(l.ends_with("names no hold for it, so its switch cannot be read"));
    }

    #[test]
    fn a_hold_check_that_fails_reads_as_held_and_one_that_says_nothing_is_named() {
        let s = fleet_base::test_util::Scratch::new("stagehold");
        let bin = s.0.join("hold");
        agent_core::exec_stub::write_exec(
            &bin,
            "#!/bin/sh\n[ \"$2\" = loud ] && echo 'held: loud since 1 by me: why'\nexit 1\n",
        );
        let bin = bin.display().to_string();
        assert_eq!(
            stage_held(&bin, "s", Some("loud"), &[]).as_deref(),
            Some("held: loud since 1 by me: why")
        );
        assert_eq!(
            stage_held(&bin, "s", Some("quiet"), &[]).as_deref(),
            Some("held: quiet since - by agent-hold: agent-hold check quiet failed, so the switch cannot be read")
        );
    }

    #[test]
    fn a_runners_hold_or_an_agent_hold_that_cannot_answer_keeps_a_review() {
        let s = fleet_base::test_util::Scratch::new("stagehold");
        let held_by = |name: &str, cases: &str| {
            let bin = s.0.join(name);
            let body = format!("#!/bin/sh\ncase \"$2\" in {cases} esac\nexit 0\n");
            agent_core::exec_stub::write_exec(&bin, &body);
            runners_held(&bin.display().to_string())
        };
        assert!(held_by("every", "runners) exit 1 ;;"));
        assert!(held_by("host", "runners.*) exit 1 ;;"));
        assert!(runners_held(&s.0.join("none").display().to_string()));
        // NEGATIVE CONTROL: the dispatch hold alone is no runners hold.
        assert!(!held_by("dispatch", "dispatch) exit 1 ;;"));
    }

    #[test]
    fn a_dispatch_switch_that_cannot_be_read_keeps_a_review() {
        let script = fleet_base::test_util::calls::Script::new();
        let none = std::env::temp_dir().join("dflow-none");
        script.env("AGENT_FACTORY_DIR", &none.display().to_string());
        let why = dispatch_hold(HOLD_BIN, &[], true);
        assert!(
            why.starts_with("held (agent-hold dispatch) by stage-registry: "),
            "{why}"
        );
        drop(script);
        let s = fleet_base::test_util::Scratch::new("stagehold");
        let gone = s.0.join("none").display().to_string();
        let unread = stage_held(&gone, "s", Some("dispatch"), &[]).unwrap();
        assert!(!was_read(&unread), "{unread}");
        // NEGATIVE CONTROL: a hold someone set was read.
        assert!(was_read(
            "held: dispatch since 2026-12-28T08:00:00-0800 by agent-1: why"
        ));
    }

    #[test]
    fn the_registry_names_each_stage_with_a_hold() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        );
        let script = fleet_base::test_util::calls::Script::new();
        script.env("AGENT_FACTORY_DIR", fixture);
        assert_eq!(
            stages().unwrap(),
            ["promote", "dispatch", "land"].map(|s| (s.to_string(), s.to_string()))
        );
        let none = std::env::temp_dir().join("dflow-none");
        script.env("AGENT_FACTORY_DIR", &none.display().to_string());
        assert_eq!(stages(), None);
    }
}
