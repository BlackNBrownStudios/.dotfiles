//! A public PR that deletes a `.local/bin` command the private repo still calls waits for the private half (ar-12262).
//! Why: #7484 deleted agentctl-inbox-triage while the private inbox-triage.conf COMMAND and agentctl-project-index
//! still ran it, and the inbox sweep exited 127 from its merge until the private half landed (2026-12-29). A crate's
//! bin is a tracked `.local/bin` link into its target, so a name either `.local/bin` still has is never missing.

use std::path::Path;

use super::{cut, fail, git, Gate};

/// The private paths read for callers: runner confs (their COMMAND lines) and every script under `.local`.
const CONFS: &str = ".config/agentctl/";
const SCRIPTS: &str = ".local/";

/// The `.local/bin` names BASE has and HEAD does not, in the repo at DIR.
// gate: none
pub(super) fn gone(dir: &str, base: &str, head: &str) -> Gate<Vec<String>> {
    let out = git(&[
        "-C",
        dir,
        "diff",
        "--name-only",
        "--no-renames",
        "--diff-filter=D",
        base,
        head,
        "--",
        ".local/bin/",
    ])
    // gate: none
    .or_else(|e| {
        fail(
            "overlay",
            format!("reading the .local/bin names {} deletes: {e}", cut(head)),
        )
    })?;
    Ok(out
        .lines()
        .filter_map(|p| p.strip_prefix(".local/bin/"))
        .filter(|n| !n.is_empty() && !n.contains('/'))
        .map(str::to_string)
        .collect())
}

/// One red for each file of the private checkout PRIVATE that calls a GONE name which neither it nor the public
/// checkout PUBLIC has in `.local/bin`. A red names the file and the command, so the refusal says which caller to fix.
pub(super) fn missing(public: &Path, private: &Path, gone: &[String]) -> Vec<String> {
    let has = |tree: &Path, name: &str| {
        tree.join(".local/bin")
            .join(name)
            .symlink_metadata()
            .is_ok()
    };
    let lost: Vec<&str> = gone
        .iter()
        .map(String::as_str)
        .filter(|n| !has(public, n) && !has(private, n))
        .collect();
    if lost.is_empty() {
        return Vec::new();
    }
    let at = private.display().to_string();
    let files = git(&["-C", &at, "ls-files", "--", CONFS, SCRIPTS]).unwrap_or_default();
    let mut out = Vec::new();
    for rel in files.lines() {
        let conf = rel.starts_with(CONFS) && rel.ends_with(".conf");
        if !conf && (!rel.starts_with(SCRIPTS) || is_doc(rel)) {
            continue;
        }
        // A binary or unreadable file runs no command by name.
        let Ok(text) = std::fs::read_to_string(private.join(rel)) else {
            continue;
        };
        for name in &lost {
            if text.lines().any(|l| calls(l, name, conf)) {
                out.push(format!("calls: private {rel} runs .local/bin/{name}, which this PR deletes and neither repo's .local/bin has"));
            }
        }
    }
    out
}

/// A doc, a test or a build output under `.local`, which runs nothing on the host.
fn is_doc(rel: &str) -> bool {
    rel.ends_with(".md")
        || rel
            .split('/')
            .any(|d| matches!(d, "tests" | "docs" | "target" | "node_modules"))
}

/// Whether LINE runs NAME: a word of a line that is no comment, and in a conf only its COMMAND.
fn calls(line: &str, name: &str, conf: bool) -> bool {
    let l = line.trim_start();
    if l.starts_with('#') || conf && !l.starts_with("COMMAND=") {
        return false;
    }
    let part = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    l.match_indices(name).any(|(i, _)| {
        !l[..i].chars().next_back().is_some_and(part)
            && !l[i + name.len()..].chars().next().is_some_and(part)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_a_whole_word_of_a_live_line_and_in_a_conf_its_command() {
        let n = "agentctl-inbox-triage";
        assert!(calls(
            r#"COMMAND="$HOME/.local/bin/agentctl-inbox-triage --watch""#,
            n,
            true
        ));
        assert!(calls(
            r#"  "$HOME/.local/bin/agentctl-inbox-triage" --backlog || true"#,
            n,
            false
        ));
        assert!(calls("agentctl-inbox-triage --link", n, false));
        assert!(!calls("# agentctl-inbox-triage --watch", n, false));
        assert!(!calls(
            "DESCRIPTION='agentctl-inbox-triage files rows'",
            n,
            true
        ));
        assert!(!calls("agentctl-inbox-triage-old", n, false));
        assert!(!calls("x agentctl-inbox-triage.log", n, false));
        assert!(!calls("notes agentctl-inbox-triagex", n, false));
    }

    #[test]
    fn a_word_inside_a_longer_name_is_no_call() {
        assert!(!calls(
            "agentctl-inbox-triage --watch",
            "inbox-triage",
            false
        ));
        assert!(calls("notes inbox-triage --watch", "inbox-triage", false));
    }

    #[test]
    fn docs_tests_and_builds_under_local_are_no_callers() {
        assert!(is_doc(".local/src/x/README.md"));
        assert!(is_doc(".local/src/x/tests/a.sh"));
        assert!(is_doc(".local/src/x/target/release/x"));
        assert!(!is_doc(".local/bin/agentctl-project-index"));
    }
}
