//! `kblab setting set` and `end` on a `who: human` key: the real kblab, `settings` script and
//! agent-core CLI, on a registry and a store in a temp dir (ar-11144).

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REGISTRY: &str = r#"{"window_max_days": 7, "confs": {}, "settings": [
  {"key": "cap.HUMAN", "label": "Cap", "type": "int", "min": 0, "max": 9, "default": 3, "who": "human"},
  {"key": "cap.ANY", "label": "Size", "type": "int", "min": 0, "max": 9, "default": 3, "who": "any"}
]}"#;

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let dir = std::env::temp_dir().join(format!("kblab-setting-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("registry.json"), REGISTRY).unwrap();
        let settings = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.local/bin/settings");
        symlink(settings, dir.join("bin/settings")).unwrap();
        let core = Path::new(env!("CARGO_BIN_EXE_kblab"))
            .with_file_name("examples")
            .join("agent-core");
        assert!(
            core.exists(),
            "{} is not built: run cargo test with no --test, which builds the examples",
            core.display()
        );
        symlink(core, dir.join("bin/agent-core")).unwrap();
        Sandbox(dir)
    }

    /// `kblab setting <words>`, with `session` the only agent variable in its env.
    fn setting(&self, words: &[&str], session: Option<(&str, &str)>) -> Output {
        let path = std::env::var("PATH").unwrap();
        fleet_base::output(
            Command::new(env!("CARGO_BIN_EXE_kblab"))
                .arg("setting")
                .args(words)
                .env_clear()
                .env("PATH", format!("{}/bin:{path}", self.0.display()))
                .env("HOME", &self.0)
                .env("SETTINGS_REGISTRY", self.0.join("registry.json"))
                .env("SETTINGS_OVERRIDES", self.0.join("overrides"))
                .envs(session),
        )
        .unwrap()
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap_or_default()
    }
}

#[test]
fn an_agent_session_cannot_set_or_end_a_human_key() {
    let b = Sandbox::new("refused");
    let set = ["set", "cap.HUMAN", "value=5", "--yes"];
    // kblab runs `settings` on the hub's audited runner, which must leave each of these on the command
    for name in ["AGENT_QUEUE_ITEM", "CLAUDE_CODE_SESSION_ID", "CLAUDECODE"] {
        let out = b.setting(&set, Some((name, "x1")));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{name}: the set went through");
        assert!(
            err.contains("cap.HUMAN is who: human, and this is an agent session")
                && err.contains(&format!("{name}=x1")),
            "{name}: {err}"
        );
        assert_eq!(b.file("overrides"), "", "{name}: an override was written");
    }
    let history = b.file("history.jsonl");
    assert_eq!(history.matches(r#""refused""#).count(), 3, "{history}");

    // with no session it is the human at a terminal, whose override an agent cannot end
    let out = b.setting(&set, None);
    assert!(out.status.success(), "{out:?}");
    let row = b.file("overrides");
    assert!(row.starts_with("cap.HUMAN|5|"), "{row}");
    let out = b.setting(
        &["end", "cap.HUMAN", "--yes"],
        Some(("AGENT_QUEUE_ITEM", "x1")),
    );
    assert!(!out.status.success(), "the end went through");
    assert_eq!(b.file("overrides"), row);
}

#[test]
fn an_agent_session_sets_an_any_key_as_itself() {
    let b = Sandbox::new("any");
    let out = b.setting(
        &["set", "cap.ANY", "value=5", "--yes"],
        Some(("CLAUDECODE", "1")),
    );
    assert!(out.status.success(), "{out:?}");
    let row = b.file("overrides");
    assert!(
        row.starts_with("cap.ANY|5|") && row.trim_end().ends_with("|hand"),
        "{row}"
    );
}
