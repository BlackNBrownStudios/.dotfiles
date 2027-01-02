//! The built `hub releases page` and `versions` over a release-state snapshot and a runs ledger of
//! their own: what each prints and how each exits.
#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use std::process::{Command, Output};

use agent_core::scratch::Scratch;

/// A home whose release-state snapshot lists one app with one cut, and whose ledger holds the
/// cut's run.
struct Sandbox(Scratch);

impl Sandbox {
    fn new() -> Sandbox {
        let root = Scratch::new("hub-releases");
        // Inside the ledger's window, which ends now.
        let now = chrono::Utc::now().timestamp();
        let at = now - 86400;
        let iso = |t: i64| chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339();
        let show = serde_json::json!({
            "generated_epoch": now,
            "rows": [{"project": "game", "id": "game-beta", "channel": "beta", "status": "ok",
                "deploys": {"source": "none", "history": []}}],
            "releases": {"game": {"line": "release", "glob": "v*-game*", "repo": "o/r", "error": null,
                "tags": [{"tag": "v0.5.3-game1", "version": "0.5.3-game1", "sha": "ab12", "at": at,
                    "prev": null}]}},
        });
        std::fs::write(root.0.join("state.json"), show.to_string()).expect("state.json");
        let run = serde_json::json!({
            "forge": "github", "repo": "o/r", "id": 7, "attempt": 2,
            "workflow": "Release builds of v0.5.3-game1", "path": ".github/workflows/release.yml",
            "title": "Release builds of v0.5.3-game1", "branch": "v0.5.3-game1",
            "event": "workflow_dispatch", "status": "completed", "conclusion": "failure",
            "created_at": iso(at), "started_at": iso(at + 60), "ended_at": iso(at + 360),
        });
        std::fs::write(root.0.join("runs.jsonl"), format!("{run}\n")).expect("runs.jsonl");
        Sandbox(root)
    }

    fn hub(&self, args: &[&str]) -> Output {
        let home = &self.0 .0;
        fleet_base::output(
            Command::new(env!("CARGO_BIN_EXE_hub"))
                .arg("releases")
                .args(args)
                .env_clear()
                .env("HOME", home)
                .env("RELEASE_STATE_DIR", home)
                .env("SCHEDULES_RUNS_LEDGER", home.join("runs.jsonl"))
                .env("SCHEDULES_JOBS_LEDGER", home.join("jobs.jsonl")),
        )
        .expect("hub runs")
    }
}

#[test]
fn page_and_versions_print_the_cuts_figures_and_an_unknown_one_exits_2() {
    let s = Sandbox::new();
    let out = s.hub(&["page", "game", "0.5.3", "--json"]);
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!("{e}: {} {said}", String::from_utf8_lossy(&out.stdout));
    });
    let release = &v["release"];
    assert_eq!(release["app"], "game", "{v}");
    let counts = &release["totals"]["counts"];
    assert_eq!(
        (&counts["runs"], &counts["failed"]),
        (&1.into(), &1.into()),
        "{v}"
    );
    assert_eq!(counts["reruns"], 1, "{v}");
    assert_eq!(release["totals"]["wall"], 360, "{v}");
    let builds = &release["cuts"][0]["workflows"][0];
    assert_eq!(builds["workflow"], "Release builds", "{v}");
    assert_eq!(builds["took"], 300, "{v}");

    let table = String::from_utf8(s.hub(&["versions", "game"]).stdout).expect("text");
    let rows: Vec<&str> = table.lines().collect();
    assert_eq!(rows.len(), 2, "{table}");
    assert!(
        rows[1].starts_with("0.5.3 ") && rows[1].contains(" red "),
        "{table}"
    );

    for (args, why) in [
        (
            vec!["page", "game", "9.9.9", "--json"],
            "no cut of version 9.9.9",
        ),
        (vec!["versions", "nogame"], "no such app: nogame"),
    ] {
        let out = s.hub(&args);
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {said}");
        assert!(said.contains(why), "{args:?}: {said}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}
