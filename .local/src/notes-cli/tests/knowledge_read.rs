//! `notes knowledge list|search|show` run as the real binary against a throwaway vault: only
//! compiled pages answer, and a name nobody has exits 1 with the closest ones.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn vault(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("knowledge-read-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let page = |t: &str, body: &str| {
        format!(
            "---\ntitle: {t}\nsummary: about {t}\nupdated: 2026-12-01\n---\n\n# {t}\n\n{body}\n"
        )
    };
    for (rel, body) in [
        ("journal/refs/gate.md", "# Gate\nthe merge gate budget\n".to_string()),
        ("knowledge/README.md", "# Knowledge\nthe merge gate budget\n".to_string()),
        (
            "knowledge/domains.toml",
            "[[domain]]\nid = \"core/ops\"\nis = \"how we ship\"\n\n[[domain]]\nid = \"projects/demo\"\nis = \"the demo\"\n"
                .to_string(),
        ),
        ("knowledge/core/ops/ci.md", page("CI", "the merge gate budget")),
        ("knowledge/core/ops/index.md", page("ops", "[[knowledge/core/ops/ci]]")),
        ("knowledge/projects/demo/index.md", page("demo", "a game")),
        ("knowledge/projects/demo/agent/tools.md", page("tools", "zebra tooling")),
        ("knowledge/_log/2026/12/2026-12-01.md", page("log", "zebra tooling")),
    ] {
        let p = root.join("notes").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let v = root.join("notes").display().to_string();
    fs::write(
        root.join("config.toml"),
        format!("vault = \"{v}\"\n[profile.personal]\nroot = \"{v}\"\n"),
    )
    .unwrap();
    root
}

fn run(root: &Path, args: &[&str]) -> Output {
    fleet_base::output(
        Command::new(env!("CARGO_BIN_EXE_notes"))
            .arg("knowledge")
            .args(args)
            .env("HOME", root)
            .env("NOTES_CONFIG", root.join("config.toml"))
            .env("NOTES_PROFILE", "personal")
            .env(
                "AGENT_ADMISSION_FILE",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../tests/fixtures/admission/admission.json"
                ),
            ),
    )
    .unwrap()
}

fn ok(root: &Path, args: &[&str]) -> String {
    let o = run(root, args);
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn list_counts_the_domains_and_names_one_domains_pages() {
    let root = vault("list");
    assert_eq!(
        ok(&root, &["list"]),
        "core/ops\t2\thow we ship\nprojects/demo\t2\tthe demo\n"
    );
    let pages = ok(&root, &["list", "ops"]);
    assert_eq!(
        pages
            .lines()
            .map(|l| l.split('\t').next().unwrap())
            .collect::<Vec<_>>(),
        ["core/ops/ci", "core/ops/index"]
    );
    assert!(pages.contains("about CI"), "{pages}");
    assert_eq!(run(&root, &["list", "nowhere"]).status.code(), Some(1));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn search_answers_with_compiled_pages_only() {
    let root = vault("search");
    let out = ok(&root, &["search", "merge", "gate", "budget"]);
    assert_eq!(
        out.lines().count(),
        1,
        "the ref and the README stay out: {out}"
    );
    assert!(out.starts_with("core/ops/ci\t"), "{out}");
    let out = ok(&root, &["search", "zebra", "tooling"]);
    assert_eq!(out.lines().count(), 1, "the diary stays out: {out}");
    assert!(out.starts_with("projects/demo/agent/tools\t"), "{out}");
    let json = ok(&root, &["search", "merge", "gate", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v[0]["name"], "core/ops/ci");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn show_takes_every_form_of_a_name_and_an_unknown_one_exits_1_with_the_closest() {
    let root = vault("show");
    let path = root
        .join("notes/knowledge/core/ops/ci.md")
        .display()
        .to_string();
    for name in [
        "core/ops/ci",
        "ci",
        "[[knowledge/core/ops/ci|CI]]",
        path.as_str(),
    ] {
        assert!(
            ok(&root, &["show", name]).contains("the merge gate budget"),
            "{name}"
        );
    }
    assert!(
        ok(&root, &["show", "core/ops"]).contains("# ops"),
        "a domain is its index"
    );
    for name in ["core/ops/merge-gate", "../journal/refs/gate"] {
        let o = run(&root, &["show", name]);
        assert_eq!(o.status.code(), Some(1), "{name}");
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("core/ops/ci"),
            "{name}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}
