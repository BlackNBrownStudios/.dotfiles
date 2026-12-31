use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The admission table every intake exemption is read from: the fixture, never the live overlay's copy.
pub const ADMISSION_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/admission/admission.json"
);

/// The settings registry every setting is read from: the public fixture, never the live overlay's copy.
pub const SETTINGS_REGISTRY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/settings/settings.json"
);

/// The factory definition whose pipeline the ledger checks a write against: the public fixture, never the
/// overlay's.
pub const FACTORY_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/factory/factory"
);

/// A dir holding only links to this checkout's `settings` and `agent-hold` CLIs, so the binary reads
/// its settings (`notes doctor`'s urgent bars) through the worktree's reader and nothing else of `.local/bin`
/// shadows a stub. `agent-hold` reads the test HOME's `.agent/holds`, so a test that sets an `intake`
/// hold there proves notes reads none (the human, 2026-12-07: "there should be no intake hold").
fn settings_bin() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("settings-bin");
    for name in ["settings", "agent-hold"] {
        let link = dir.join(name);
        if fs::symlink_metadata(&link).is_err() {
            fs::create_dir_all(&dir).unwrap();
            let cli = format!("{}/../../bin/{name}", env!("CARGO_MANIFEST_DIR"));
            // Tests run in parallel: another may have made the link first.
            if let Err(e) = std::os::unix::fs::symlink(cli, &link) {
                assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{e}");
            }
        }
    }
    // `agentctl enabled inbox-triage` reads on, so an automated add waits in the outbox as the
    // tests expect, whatever the workstation's own switch says (ar-7321); a test that passes
    // `NOTES_TEST_TRIAGE=1` reads it off, so the writer files its own row (ar-7422).
    let agentctl = dir.join("agentctl");
    let stub = "#!/bin/sh\n[ \"$*\" = \"enabled inbox-triage\" ] && exit \"${NOTES_TEST_TRIAGE:-0}\"\nexit 2\n";
    if fs::read_to_string(&agentctl).ok() != Some(agent_core::exec_stub::script(stub)) {
        let tmp = dir.join(format!(
            ".agentctl.{}.{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        agent_core::exec_stub::write_exec(&tmp, stub);
        #[allow(
            clippy::disallowed_methods,
            reason = "a real move: the stub, staged and probed past ETXTBSY, to its name"
        )]
        fs::rename(&tmp, &agentctl).unwrap();
    }
    dir
}

/// The caller `agent-panel caller` would derive for a writer a test describes by the old facts: a queue
/// item (a dispatched session), a session id alone (one the human opened), an `AGENTCTL_NAME` alone (a
/// machine), or none (a person). The notes binary under `cargo test` reads it from `AGENT_CALLER_FAKE`
/// (agent-core's `fixtures` feature); a release binary never does.
pub fn fake_caller(env: &[(&str, &str)]) -> String {
    let get = |k: &str| env.iter().find(|(n, _)| *n == k).map_or("", |(_, v)| *v);
    let (item, session, runner) = (
        get("AGENT_QUEUE_ITEM"),
        get("CLAUDE_CODE_SESSION_ID"),
        get("AGENTCTL_NAME"),
    );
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

/// `c` run as the writer `env` describes: those variables, the caller derived from them, the fixture
/// admission table (or the one `env` names in `AGENT_ADMISSION_FILE`) in place of the overlay's, and the settings CLI on the fixture registry. Its
/// overrides are the test HOME's `.agent/settings/overrides` (empty until a test writes a row), so a
/// setting is the registry's default unless the test sets one; its holds are the test HOME's
/// `.agent/holds`, which no intake check reads.
pub fn as_writer(c: &mut Command, env: &[(&str, &str)]) {
    for k in [
        "AGENT_QUEUE_ITEM",
        "CLAUDE_CODE_SESSION_ID",
        "AGENTCTL_NAME",
    ] {
        c.env_remove(k);
    }
    for (k, v) in env {
        c.env(k, v);
    }
    let path = c
        .get_envs()
        .find(|(k, _)| *k == "PATH")
        .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
    for k in [
        "SETTINGS_OVERRIDES",
        "SETTINGS_HISTORY",
        "SETTINGS_NOW",
        "AGENT_HOLD_DIR",
    ] {
        c.env_remove(k);
    }
    // A test may plant its own admission table (a row turned off); every other run reads the fixture.
    let admission = env
        .iter()
        .find(|(k, _)| *k == "AGENT_ADMISSION_FILE")
        .map_or(ADMISSION_FILE, |(_, v)| *v);
    c.env("AGENT_CALLER_FAKE", fake_caller(env))
        .env("AGENT_ADMISSION_FILE", admission)
        .env("SETTINGS_REGISTRY", SETTINGS_REGISTRY)
        .env("AGENT_FACTORY_DIR", FACTORY_DIR)
        .env("PATH", format!("{}:{path}", settings_bin().display()));
}
