//! The programs a pass works through, stood in for by one shell script, so a test holds what a
//! step runs and what it does with each answer, and no real program is reached.

use super::{Line, Pass};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

const PROGRAMS: [&str; 8] = [
    "notes",
    "agent-ask",
    "agent-queue",
    "agent-hold",
    "agentctl",
    "agentctl-run",
    "fleet-dispatch",
    crate::standing::SYSTEMS_BIN,
];

/// The stand-ins' directory, removed when the test ends.
pub(super) struct Stubs {
    pub(super) dir: PathBuf,
}

impl Stubs {
    /// Every call so far, as `<program> <args>`.
    pub(super) fn calls(&self) -> Vec<String> {
        self.lines("calls")
    }

    /// The calls that start with `head`, each without it.
    pub(super) fn after(&self, head: &str) -> Vec<String> {
        let calls = self.calls();
        let of = calls.iter().filter_map(|c| c.strip_prefix(head));
        of.map(str::to_string).collect()
    }

    /// Adds events to the chain event log the pass reads: when, action, from, to, text, why.
    pub(super) fn record(&self, events: &[[&str; 6]]) {
        let line = |[ts, action, from, to, text, why]: &[&str; 6]| {
            serde_json::json!({"ts": ts, "action": action, "from": from, "to": to, "text": text,
                "why": why})
            .to_string()
        };
        let mut all = self.lines("ingest.jsonl");
        all.extend(events.iter().map(line));
        std::fs::write(self.dir.join("ingest.jsonl"), all.join("\n") + "\n").unwrap();
    }

    /// The lines of the file `name` a case or the model wrote (`prompt`: what the model was given).
    pub(super) fn lines(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.join(name)).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }
}

impl Drop for Stubs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A line of the sheet `from` that says `text`.
pub(super) fn line(from: &str, text: &str) -> Line {
    Line {
        from: from.into(),
        raw: format!("- {text}"),
        text: text.into(),
        ..Default::default()
    }
}

/// The arm of a call that starts with `call`, which runs `body`.
pub(super) fn arm(call: &str, body: &str) -> String {
    format!("\"{call}\"*) {body} ;;\n")
}

/// A pass whose programs answer by `cases`, the arms of a shell `case` on `<program> <args>`
/// (`$d` is the stand-ins' directory); a call no arm takes exits 0 and says nothing.
pub(super) fn stubbed(cases: &str) -> (Pass, Stubs) {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("triage-stub-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let body = format!(
        "#!/bin/sh\nd='{}'\ncall=\"${{0##*/}} $*\"\nprintf '%s\\n' \"$call\" >>\"$d/calls\"\n\
         case \"$call\" in agentctl-run*) cat >>\"$d/prompt\" ;; esac\n\
         case \"$call\" in\n{cases}\nesac\nexit 0\n",
        dir.display()
    );
    agent_core::exec_stub::write_exec(&dir.join("stub"), &body);
    for name in PROGRAMS {
        std::os::unix::fs::symlink("stub", dir.join(name)).unwrap();
    }
    for (name, text) in [
        ("ask.md", "{{q}} / {{evidence_lines}} / {{details}}\n"),
        ("area.md", "{{listing}}\n{{project_systems}}\n{{feature_epics}}\n"),
        ("priority.md", "{{listing}}\n"),
        (
            "route.md",
            "{{batch}}\nopen: {{open}}\nclosest: {{closest}}\nepics: {{epics}}\nsystems: {{systems}}\nunattended: {{unattended}}\n",
        ),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let mut p = Pass {
        bin: dir.clone(),
        prompts: dir.clone(),
        record: dir.join("ingest.jsonl"),
        max: 8,
        cmd: vec!["agentctl-run".into()],
        ..Default::default()
    };
    p.env.state_dir = dir.join("state");
    p.env.ask_root = dir.join("asks");
    (p, Stubs { dir })
}
