use std::process::Command;

/// The admission table every intake exemption is read from: the fixture, never the live overlay's copy.
pub const ADMISSION_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/admission/admission.json"
);

/// The caller `agent-panel caller` would derive for a writer a test describes by the old facts: a queue
/// item (a dispatched session), a session id alone (one the human opened), an `AGENTCTL_NAME` alone (a
/// machine), or none (a person). The notes binary under `cargo test` reads it from `AGENT_CALLER_FAKE`
/// (agent-core's `fixtures` feature); a release binary never does.
pub fn fake_caller(env: &[(&str, &str)]) -> String {
    let get = |k: &str| env.iter().find(|(n, _)| *n == k).map_or("", |(_, v)| *v);
    let (item, session, runner) = (get("AGENT_QUEUE_ITEM"), get("CLAUDE_CODE_SESSION_ID"), get("AGENTCTL_NAME"));
    let kind = if !item.is_empty() {
        "session"
    } else if session.is_empty() && !runner.is_empty() {
        "machine"
    } else {
        "human"
    };
    format!(
        r#"{{"kind":"{kind}","item":"{item}","session":"{session}","claude":{},"unit":"agentctl@{runner}.service"}}"#,
        !item.is_empty() || !session.is_empty()
    )
}

/// `c` run as the writer `env` describes: those variables, and the caller derived from them.
pub fn as_writer(c: &mut Command, env: &[(&str, &str)]) {
    for (k, v) in env {
        c.env(k, v);
    }
    c.env("AGENT_CALLER_FAKE", fake_caller(env));
}

/// `c` run as a person at a terminal: no queue item, session or runner in its environment, and the fixture
/// admission table in place of the overlay's.
pub fn as_person(c: &mut Command) {
    for k in ["AGENT_QUEUE_ITEM", "CLAUDE_CODE_SESSION_ID", "AGENTCTL_NAME"] {
        c.env_remove(k);
    }
    c.env("AGENT_CALLER_FAKE", fake_caller(&[])).env("AGENT_ADMISSION_FILE", ADMISSION_FILE);
}
