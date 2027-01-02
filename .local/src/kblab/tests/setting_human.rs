//! `kblab setting set` and `end` on a `who: human` key: the real kblab and `settings` CLI, on a registry and a store in a temp dir (ar-11144).

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use agent_core::scratch::Scratch;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Output};

const REGISTRY: &str = r#"{"window_max_days": 7, "confs": {}, "settings": [
  {"key": "cap.HUMAN", "label": "Cap", "type": "int", "min": 0, "max": 9, "default": 3, "who": "human"},
  {"key": "cap.ANY", "label": "Size", "type": "int", "min": 0, "max": 9, "default": 3, "who": "any"}
]}"#;

struct Sandbox(Scratch);

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let dir = Scratch::new(&format!("kblab-setting-{tag}"));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("registry.json"), REGISTRY).unwrap();
        let settings = Path::new(env!("CARGO_BIN_EXE_kblab"))
            .with_file_name("examples")
            .join("settings");
        assert!(
            settings.exists(),
            "{} is not built: run cargo test with no --test, which builds the examples",
            settings.display()
        );
        symlink(settings, dir.join("bin/settings")).unwrap();
        Sandbox(dir)
    }

    /// `kblab setting <words>`, with `session` the only agent variable in its env; the process tree
    /// reads as a human's terminal.
    fn setting(&self, words: &[&str], session: Option<(&str, &str)>) -> Output {
        self.setting_as(r#"{"kind":"human"}"#, words, session)
    }

    /// [`Self::setting`], where the process tree reads as `caller`.
    fn setting_as(&self, caller: &str, words: &[&str], session: Option<(&str, &str)>) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_kblab"));
        c.arg("setting").args(words);
        self.run(c.env_clear().env("AGENT_CALLER_FAKE", caller).envs(session))
    }

    /// `c` on this sandbox's registry and store.
    fn run(&self, c: &mut Command) -> Output {
        let path = std::env::var("PATH").unwrap();
        fleet_base::output(
            c.env("PATH", format!("{}/bin:{path}", self.0.display()))
                .env("HOME", self.0.as_os_str())
                .env("SETTINGS_REGISTRY", self.0.join("registry.json"))
                .env("SETTINGS_OVERRIDES", self.0.join("overrides")),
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

/// A process named claude runs the command with nothing else in its environment.
#[test]
#[cfg(target_os = "linux")]
fn an_agent_above_a_cleared_environment_cannot_set_a_human_key() {
    use std::os::unix::process::CommandExt;
    let b = Sandbox::new("cleared");
    for (cmd, key, sets) in [
        ("kblab", "cap.HUMAN", false),
        ("settings", "cap.HUMAN", false),
        // NEGATIVE CONTROL: the same run sets a who: any key.
        ("settings", "cap.ANY", true),
    ] {
        let script = match cmd {
            "kblab" => format!("\"$0\" setting set {key} value=5 --yes; exit $?"),
            _ => format!("settings set {key} 5; exit $?"),
        };
        let mut claude = Command::new("bash");
        claude
            .arg0("claude")
            .args(["-c", &script, env!("CARGO_BIN_EXE_kblab")])
            .env_clear();
        let out = b.run(&mut claude);
        assert_eq!(out.status.success(), sets, "{cmd} {key}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.contains("this is an agent session"), !sets, "{err}");
        assert_eq!(b.file("overrides").contains(key), sets, "{cmd} {key}");
    }
}

#[test]
fn a_caller_the_process_tree_does_not_show_cannot_set_a_human_key() {
    let b = Sandbox::new("unknown");
    let set = ["set", "cap.HUMAN", "value=5", "--yes"];
    let out = b.setting_as(r#"{"kind":"unknown"}"#, &set, None);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "the set went through");
    assert!(err.contains("does not show who runs this"), "{err}");
    assert_eq!(b.file("overrides"), "");
    let history = b.file("history.jsonl");
    assert!(history.contains(r#""unknown""#), "{history}");
}

/// The hub's audited route on the human's click sets a human key as agent-web, and a machine's or a
/// dispatched run may only end it.
#[test]
fn the_hub_sets_a_human_key_and_an_unattended_run_only_ends_it() {
    let b = Sandbox::new("hub");
    let settings = |caller: &str, words: &[&str]| {
        b.run(
            Command::new(b.0.join("bin/settings"))
                .args(words)
                .env_clear()
                .env("AGENT_CALLER_FAKE", caller)
                .env("AGENT_AUDITED", std::process::id().to_string()),
        )
    };
    let out = settings(r#"{"kind":"human"}"#, &["set", "cap.HUMAN", "5"]);
    assert!(out.status.success(), "{out:?}");
    let row = b.file("overrides");
    assert!(
        row.starts_with("cap.HUMAN|5|") && row.trim_end().ends_with("|agent-web"),
        "{row}"
    );
    for kind in ["machine", "dispatch"] {
        let caller = format!(r#"{{"kind":"{kind}"}}"#);
        for words in [
            &["set", "cap.HUMAN", "7"][..],
            &["promote", "cap.HUMAN", "--dry-run"],
        ] {
            let out = settings(&caller, words);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{kind} {words:?} went through");
            assert!(
                err.contains(&format!("this is an unattended run ({kind})")),
                "{kind} {words:?}: {err}"
            );
            assert_eq!(b.file("overrides"), row, "{kind} {words:?}");
        }
        // NEGATIVE CONTROL: it sets a who: any key.
        let out = settings(&caller, &["set", "cap.ANY", "7"]);
        assert!(out.status.success(), "{kind}: {out:?}");
        let out = settings(&caller, &["end", "cap.ANY"]);
        assert!(out.status.success(), "{kind}: {out:?}");
    }
    let history = b.file("history.jsonl");
    assert!(
        history.contains(r#""machine""#) && history.contains(r#""dispatch""#),
        "{history}"
    );
    let out = settings(r#"{"kind":"machine"}"#, &["end", "cap.HUMAN"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!b.file("overrides").contains("cap.HUMAN|"));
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
