//! The worker of an item's stage (docs/factory.md, "How a worker is applied"): what the factory
//! definition's `workers` say of the harness, model, floor, effort and role a start runs on, laid on a
//! copy of the item. The round and the start read that copy, so they cannot disagree. What the item or
//! the command line names itself wins. Nothing here is written back to the queue.

use super::{key_text, launch, routing, sys};
use crate::land::{stage, stage_finish, stage_route};
use crate::run::{env::CallEnv, role};
use agent_core::factory::{Factory, Worker, AUTO};
use fleet_base::json::Value;

/// The keys a worker lays beside the item's own, stripped first: a queue item never sets one.
const HARNESS: &str = "worker_harness";
const MODEL: &str = "worker_model";
const FLOOR: &str = "worker_floor";
const DENIED: &str = "worker_denied";

/// The harness the item's worker names, empty when a start picks it.
pub fn harness(it: &Value) -> String {
    key_text(it, HARNESS)
}

/// Whether the item's model is its worker's, not a pin of its own.
pub fn names_model(it: &Value) -> bool {
    !key_text(it, MODEL).is_empty()
}

/// The lowest lane model-lane may pick for the item, empty for no floor.
pub fn floor(it: &Value) -> String {
    key_text(it, FLOOR)
}

/// The tools the worker's role denies, comma-separated.
pub fn denied(it: &Value) -> String {
    key_text(it, DENIED)
}

/// Whether the queued item `slug` goes to a cloud session, its worker read first. One whose worker
/// cannot be read does not: its start refuses it and says why.
pub fn cloud_routed(slug: &str) -> bool {
    let laid = sys::show(slug).and_then(|it| lay(&it, "").ok());
    laid.is_some_and(|it| routing::cloud_routed(&it))
}

/// The item with its worker laid on it, for a pick or a fresh start; `asked` is the harness the command
/// line names, or empty.
pub fn lay(raw: &Value, asked: &str) -> Result<Value, String> {
    with_worker(raw, |it, w, denied| fresh(it, w, denied, asked))
}

/// The item with its worker's effort and role laid on it, for a resume: the conversation keeps the
/// harness and model its start ran.
pub fn lay_resumed(raw: &Value) -> Result<Value, String> {
    with_worker(raw, |it, _, _| key_text(it, "agent"))
}

fn with_worker(
    raw: &Value,
    place: impl FnOnce(&mut Value, &Worker, &str) -> String,
) -> Result<Value, String> {
    let mut it = raw.clone();
    if key_text(raw, "slug").is_empty() {
        return Ok(it);
    }
    for key in [HARNESS, MODEL, FLOOR, DENIED] {
        it.remove(key);
    }
    let def = stage::definition(&it)?;
    let name = stage_of(&def, &it)?;
    let w = def.worker(&name)?;
    let denied = role_denies(&w.role).map_err(|why| format!("stage {name}: {why}"))?;
    let on = place(&mut it, w, &denied);
    if key_text(&it, "effort").is_empty() && w.effort != AUTO {
        it.put("effort", Value::Str(w.effort.clone()));
    }
    if let Some(floor) = &w.floor {
        it.put(FLOOR, Value::Str(floor.clone()));
    }
    if !denied.is_empty() {
        // Only claude takes --disallowedTools.
        if !["", "claude"].contains(&on.as_str()) {
            return Err(format!(
                "stage {name}: role {} denies {denied}, which {on} cannot be held to",
                w.role
            ));
        }
        it.put(DENIED, Value::Str(denied));
    }
    Ok(it)
}

/// Lays the worker's harness and model on an item that names neither itself; the harness the start is
/// known to run on, or empty.
fn fresh(it: &mut Value, w: &Worker, denied: &str, asked: &str) -> String {
    if routing::own_harness(it) {
        return if asked.is_empty() {
            key_text(it, "agent")
        } else {
            asked.into()
        };
    }
    let own_model = !launch::pin(it).is_empty();
    let named = w.harness != AUTO && !own_model;
    let harness = if named {
        w.harness.as_str()
    } else if (w.model != AUTO && !own_model) || !denied.is_empty() {
        "claude" // a model with no harness is a Claude one, and only claude is held to a denial
    } else {
        return asked.into();
    };
    if !asked.is_empty() && asked != harness {
        return asked.into();
    }
    it.put("agent", Value::Str(harness.into()));
    it.put(HARNESS, Value::Str(harness.into()));
    it.remove("routed");
    if own_model {
        return harness.into();
    }
    if w.model == AUTO {
        it.remove("model");
    } else {
        it.put("model", Value::Str(w.model.clone()));
        it.put(MODEL, Value::Str(w.model.clone()));
        it.put("pin", Value::Str("1".into()));
    }
    harness.into()
}

/// The stage the item runs next: the one recorded on it, the author's once its stage has run, else the
/// one the entry rules start it at.
fn stage_of(def: &Factory, it: &Value) -> Result<String, String> {
    let initial = stage_finish::initial_stage(def, it);
    if !key_text(it, "factory_stage").is_empty() {
        return initial.map(str::to_owned);
    }
    if let Ok(stage) = initial {
        if !key_text(it, &stage_route::runs_key(stage)).is_empty() {
            return Ok(stage.to_owned());
        }
    }
    let entry = def.entry_stage(&stage_route::item_facts(it));
    entry
        .map(str::to_owned)
        .ok_or_else(|| "no factory entry rule takes the item".into())
}

/// The tools role `name` denies. A role that asks for what a dispatched session cannot be held to is
/// refused, never run without it.
fn role_denies(name: &str) -> Result<String, String> {
    let dir = crate::stage_hold::definition_dir();
    let roles = dir.parent().unwrap_or(&dir).join("roles");
    // The role's own words, not what a runner's environment around this call gives.
    let mut env = CallEnv::default();
    env.unset("SANDBOX_PROFILE");
    env.unset("GH_TOKEN_FILE");
    let role = role::load_in(&roles, name, &env).map_err(|e| e.1)?;
    for (key, value) in [
        ("ROLE_FAMILY_EXCLUDE", &role.family_exclude),
        ("SANDBOX_PROFILE", &role.sandbox_profile),
    ] {
        if !value.is_empty() {
            return Err(format!(
                "role {name} sets {key}, which a dispatched session cannot be held to"
            ));
        }
    }
    Ok(role.denied_tools())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use fleet_base::json;
    use fleet_base::test_util::{calls::Script, Scratch};

    const FIXTURE: &str =
        include_str!("../../../../../tests/fixtures/factory/factory/factory.json");
    pub const BUILD: &str = "ROLE_WRITE=yes\nROLE_TASK=yes\nROLE_BASH=yes\nROLE_MCP=build\nROLE_MCP_DENY=\"\"\nROLE_APPROVE=\"\"\n";
    const ITEM: &str = r#"{"slug":"x","project":"game","type":"fix","task":"fix it"}"#;

    /// A factory tree whose workers are the fixture's with each `(worker, key, value)` of `edits` set
    /// (`-` removes the key) and whose build role is `role`, read while the two returned live.
    pub fn tree(edits: &[(&str, &str, &str)], role: &str) -> (Scratch, Script) {
        let s = Scratch::new("stageworker");
        let mut def = json::parse(FIXTURE).unwrap();
        let mut workers = def.at("workers").clone();
        for (who, key, value) in edits {
            let mut w = workers.at(who).clone();
            if *value == "-" {
                w.remove(key);
            } else {
                w.put(key, Value::Str((*value).into()));
            }
            workers.put(who, w);
        }
        def.put("workers", workers);
        for d in ["factory", "roles"] {
            std::fs::create_dir_all(s.0.join(d)).unwrap();
        }
        std::fs::write(s.0.join("factory/factory.json"), def.to_json()).unwrap();
        std::fs::write(s.0.join("roles/build.role"), role).unwrap();
        let names = r#"{"harnesses":{"claude":{},"codex":{}}}"#;
        std::fs::write(s.0.join("harnesses.json"), names).unwrap();
        let script = Script::new();
        let dir = s.0.join("factory").display().to_string();
        script.env("AGENT_FACTORY_DIR", &dir);
        (s, script)
    }

    fn on<T>(edits: &[(&str, &str, &str)], role: &str, f: impl FnOnce() -> T) -> T {
        let _held = tree(edits, role);
        f()
    }

    fn v(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    fn text(it: &Value, keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| key_text(it, k)).collect()
    }

    const CODEX: &[(&str, &str, &str)] = &[
        ("builder", "harness", "codex"),
        ("builder", "model", "sol"),
        ("builder", "floor", "-"),
    ];

    #[test]
    fn a_worker_all_auto_lays_its_floor_alone() {
        let it = on(&[], BUILD, || lay(&v(ITEM), "")).unwrap();
        assert_eq!(floor(&it), "sonnet");
        let empty = ["agent", "model", "pin", "effort", HARNESS, MODEL, DENIED];
        assert!(text(&it, &empty).iter().all(String::is_empty), "{it:?}");
    }

    #[test]
    fn the_definition_alone_sets_harness_model_and_effort() {
        let mut edits = CODEX.to_vec();
        edits.push(("builder", "effort", "high"));
        let it = on(&edits, BUILD, || lay(&v(ITEM), "")).unwrap();
        assert_eq!(
            text(&it, &["agent", HARNESS, "model", "effort", FLOOR]),
            ["codex", "codex", "sol", "high", ""]
        );
        assert!(names_model(&it) && routing::pinned(&it));
        // a model with no harness runs on claude
        let opus = [("builder", "model", "opus"), ("builder", "floor", "-")];
        let it = on(&opus, BUILD, || lay(&v(ITEM), "")).unwrap();
        assert_eq!(text(&it, &[HARNESS]), ["claude"]);
        assert_eq!(launch::pin(&it), "opus");
    }

    #[test]
    fn what_the_item_or_the_command_line_names_wins() {
        let own = r#"{"slug":"x","agent":"codex","model":"mine","effort":"low"}"#;
        let opus = [
            ("builder", "model", "opus"),
            ("builder", "floor", "-"),
            ("builder", "effort", "max"),
        ];
        let it = on(&opus, BUILD, || lay(&v(own), "")).unwrap();
        assert_eq!(
            text(&it, &["agent", "model", "effort", HARNESS]),
            ["codex", "mine", "low", ""]
        );
        // a claude model pinned by hand
        let pin = r#"{"slug":"x","model":"haiku"}"#;
        let it = on(CODEX, BUILD, || lay(&v(pin), "")).unwrap();
        assert_eq!(text(&it, &["agent", "model", HARNESS]), ["", "haiku", ""]);
        // the command line's harness
        let it = on(CODEX, BUILD, || lay(&v(ITEM), "claude")).unwrap();
        assert_eq!(text(&it, &[HARNESS, "model"]), ["", ""]);
        // NEGATIVE CONTROL: a route's own record is no pin, so the worker is read again
        let routed = r#"{"slug":"x","agent":"go","routed":"go","model":"glm","sessions":"a"}"#;
        let it = on(CODEX, BUILD, || lay(&v(routed), "")).unwrap();
        assert_eq!(
            text(&it, &["agent", "model", "routed"]),
            ["codex", "sol", ""]
        );
    }

    #[test]
    fn a_resume_keeps_its_harness_and_model() {
        let mut edits = CODEX.to_vec();
        edits.push(("builder", "effort", "high"));
        let ran = r#"{"slug":"x","agent":"claude","model":"opus","sessions":"a"}"#;
        let it = on(&edits, BUILD, || lay_resumed(&v(ran))).unwrap();
        assert_eq!(
            text(&it, &["agent", "model", "effort", HARNESS]),
            ["claude", "opus", "high", ""]
        );
    }

    #[test]
    fn the_stage_picks_the_worker() {
        let edits = [
            ("planner", "effort", "low"),
            ("builder", "effort", "medium"),
            ("reviewer", "effort", "high"),
        ];
        let effort = |item: &str| {
            let it = on(&edits, BUILD, || lay(&v(item), "")).unwrap();
            key_text(&it, "effort")
        };
        assert_eq!(effort(ITEM), "medium");
        assert_eq!(effort(r#"{"slug":"x","size":"l"}"#), "low");
        assert_eq!(effort(r#"{"slug":"x","factory_stage":"review"}"#), "high");
        // an L item handed back to its author's stage is built, not planned again
        let back = r#"{"slug":"x","size":"l","stage_runs_build":"1"}"#;
        assert_eq!(effort(back), "medium");
    }

    #[test]
    fn a_roles_denials_hold_the_start_to_claude() {
        let no_bash = BUILD.replace("ROLE_BASH=yes", "ROLE_BASH=no");
        let it = on(&[], &no_bash, || lay(&v(ITEM), "")).unwrap();
        assert_eq!(text(&it, &[DENIED, HARNESS]), ["Bash", "claude"]);
        let refused = |edits: &[(&str, &str, &str)], item: &str, asked: &str| {
            let e = on(edits, &no_bash, || lay(&v(item), asked)).unwrap_err();
            assert!(
                e.contains("role build denies Bash") && e.contains("codex"),
                "{e}"
            );
        };
        refused(CODEX, ITEM, "");
        refused(&[], ITEM, "codex");
        refused(&[], r#"{"slug":"x","agent":"codex"}"#, "");
    }

    #[test]
    fn what_cannot_be_read_or_enforced_is_refused_by_name() {
        let err = |role: &str, item: &str| on(&[], role, || lay(&v(item), "")).unwrap_err();
        let family = format!("{BUILD}ROLE_FAMILY_EXCLUDE=anthropic\n");
        assert!(err(&family, ITEM).contains("ROLE_FAMILY_EXCLUDE"));
        assert!(err("ROLE_WRITE=yes\n", ITEM).contains("ROLE_TASK"));
        let land = r#"{"slug":"x","factory_stage":"land"}"#;
        assert!(err(BUILD, land).contains("stage land has no worker"));
        let bad = [("builder", "harness", "codex")];
        let e = on(&bad, BUILD, || lay(&v(ITEM), "")).unwrap_err();
        assert!(e.contains("builder") && e.contains("needs a model"), "{e}");
    }
}
