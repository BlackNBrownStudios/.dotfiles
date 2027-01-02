//! A public PR that deletes a command the private repo still calls waits for the private half (ar-12262).
//! Why: #7484 deleted agentctl-inbox-triage while the private inbox-triage.conf COMMAND and agentctl-project-index
//! still ran it, and the inbox sweep exited 127 from its merge until the private half landed (2026-12-29). #7562 did
//! the same from `.config/shared-hooks`: it deleted archive-stale-plans.sh while plan-archive.conf ran it, and the
//! 04:15 run exited 127 (2026-12-30, ar-12479). #8026 deleted `.local/lib/forge-pr.sh` while the private
//! watch-companion-loop sourced it, and private main was red until its half landed an hour later (2026-12-31, ar-13155).
//! #8108 deleted `.local/src/claude-recall/warm.sh` while recall-warm.conf ran it, and each run exited 127 until its half
//! landed (2027-01-01, ar-13437).
//! So each public dir a private file runs or sources from is read, and every private file that can
//! run one: a runner conf's COMMAND, a shell script or a Python one (by the whole path) under `.local`, `.config` or
//! `.claude`, and a systemd unit. A
//! crate's bin is a tracked `.local/bin` link into its target, so a path either repo still has is never missing. A path
//! the PR adds is read too: a private PR that calls it is red at the public base, so the pair reads as checked both ways
//! and the public PR lands first, its private half next, never the private half first onto a command not yet live.

use std::io::ErrorKind;
use std::path::Path;

use super::{cut, fail, git, Gate};

/// The private paths read for callers: runner confs (their COMMAND lines), the shell scripts under SCRIPTS and the
/// systemd units under UNITS (their Exec lines source and run shared-hooks scripts).
const CONFS: &str = ".config/agentctl/";
pub(super) const SCRIPTS: [&str; 3] = [".local/", ".config/", ".claude/"];
const UNITS: &str = ".config/systemd/";

/// The dirs a private file runs a public command from: `.local/bin` by PATH, `.config/shared-hooks`, the sourced
/// `.local/lib` and a tool's own dir under `.local/src` by `$HOME` path.
const COMMANDS: [&str; 4] = [".local/bin/", ".config/shared-hooks/", LIB, SRC];

/// The dir whose files are used by path only, never typed as a command, so a doc's bare `fmt.sh` names none of them.
pub(super) const LIB: &str = ".local/lib/";

/// The tools' source dirs, read at any depth. Two tools can each hold a `lib.sh`, so a file here counts only by its
/// whole path.
pub(super) const SRC: &str = ".local/src/";

/// The command paths under COMMANDS that one of BASE and HEAD has and the other does not, in the repo at DIR.
// gate: none
pub(super) fn changed(dir: &str, base: &str, head: &str) -> Gate<Vec<String>> {
    let mut args = vec![
        "-C",
        dir,
        "diff",
        "--name-only",
        "--no-renames",
        "--diff-filter=AD",
        base,
        head,
        "--",
    ];
    args.extend(COMMANDS);
    let out = git(&args)
        // gate: none
        .or_else(|e| {
            fail(
                "overlay",
                format!("reading the commands {} adds or deletes: {e}", cut(head)),
            )
        })?;
    Ok(out
        .lines()
        .filter(|p| command(p))
        .map(str::to_string)
        .collect())
}

/// Whether the repo path REL is a command a private file can run: a file right in one of COMMANDS, or at any depth
/// under SRC, not a doc.
fn command(rel: &str) -> bool {
    COMMANDS.iter().any(|d| {
        rel.strip_prefix(d)
            .is_some_and(|n| !n.is_empty() && (*d == SRC || !n.contains('/')) && !is_doc(n))
    })
}

/// One red for each file of the private checkout PRIVATE that calls a CHANGED command path which neither it nor the
/// public checkout PUBLIC has. A red names the file and the command, so the refusal says which caller to fix.
/// A private tree that cannot be read refuses: a scan that saw no file would pass the deletion unchecked.
// gate: none
pub(super) fn missing(public: &Path, private: &Path, changed: &[String]) -> Gate<Vec<String>> {
    let lost = lost(public, private, changed);
    if lost.is_empty() {
        return Ok(Vec::new());
    }
    let at = private.display().to_string();
    // gate: none
    let mut args = vec!["-C", &at, "ls-files", "--"];
    args.extend(SCRIPTS);
    let files =
        git(&args).or_else(|e| fail("overlay", format!("listing the private callers: {e}")))?;
    let mut out = Vec::new();
    for rel in files.lines() {
        let conf = rel.starts_with(CONFS) && rel.ends_with(".conf");
        let unit = rel.starts_with(UNITS)
            && [".service", ".timer", ".path"]
                .iter()
                .any(|x| rel.ends_with(x));
        if !conf && is_doc(rel) {
            continue;
        }
        let text = match std::fs::read_to_string(private.join(rel)) {
            Ok(text) => text,
            // A binary file or a dangling link runs no command by name.
            Err(e) if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) => continue,
            // gate: none
            Err(e) => return fail("overlay", format!("reading private {rel}: {e}")),
        };
        let by_name = conf || unit || shell(rel, &text);
        if !by_name && !python(rel, &text) {
            continue;
        }
        for path in &lost {
            // A bare name in Python is as often data as a call, so only the whole path counts there, as for SRC.
            let name: &str = if by_name && !path.starts_with(SRC) {
                path.rsplit('/').next().unwrap_or(path)
            } else {
                path
            };
            if text.lines().any(|l| calls(l, name, conf)) {
                out.push(format!(
                    "calls: private {rel} runs {path}, which neither repo has with this pair"
                ));
            }
        }
    }
    Ok(out)
}

/// The CHANGED command paths that neither the public checkout PUBLIC nor the private one PRIVATE has.
pub(super) fn lost<'a>(public: &Path, private: &Path, changed: &'a [String]) -> Vec<&'a str> {
    let has = |tree: &Path, rel: &str| tree.join(rel).symlink_metadata().is_ok();
    changed
        .iter()
        .map(String::as_str)
        .filter(|n| !has(public, n) && !has(private, n))
        .collect()
}

/// A doc, a test or a build output under `.local`, which runs nothing on the host.
pub(super) fn is_doc(rel: &str) -> bool {
    rel.ends_with(".md")
        || rel
            .split('/')
            .any(|d| matches!(d, "tests" | "docs" | "target" | "node_modules"))
}

/// Whether the file REL holding TEXT is a Python script: a `.py` name, or python on its `#!` line. The private
/// model-lane runs bash that sources `$HOME/.local/lib/agent-proof.sh` (ar-13155 review).
fn python(rel: &str, text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default();
    rel.ends_with(".py") || first.starts_with("#!") && first.contains("python")
}

/// Whether the file REL holding TEXT is a shell script: a `.sh` or `.bash` name, or a shell on its `#!` line. A
/// Rust or data file that names a command only mentions it.
pub(super) fn shell(rel: &str, text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default();
    rel.ends_with(".sh")
        || rel.ends_with(".bash")
        || first.starts_with("#!")
            && first
                .split(['/', ' '])
                .any(|w| matches!(w, "sh" | "bash" | "zsh" | "dash"))
}

/// Whether LINE runs NAME: a whole word of the line before any comment, and in a conf only its COMMAND.
pub(super) fn calls(line: &str, name: &str, conf: bool) -> bool {
    let l = line.trim_start();
    if l.starts_with('#') || conf && !l.starts_with("COMMAND=") {
        return false;
    }
    // A `#` after a blank opens a comment in shell, as in a conf.
    let l = l
        .match_indices('#')
        .find(|(i, _)| l[..*i].ends_with([' ', '\t']))
        .map_or(l, |(i, _)| &l[..i]);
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
        assert!(!calls("echo done # agentctl-inbox-triage", n, false));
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
    fn only_shell_scripts_outside_docs_tests_and_builds_are_callers() {
        assert!(is_doc(".local/src/x/README.md"));
        assert!(is_doc(".local/src/x/tests/a.sh"));
        assert!(is_doc(".local/src/x/target/release/x"));
        assert!(!is_doc(".local/bin/agentctl-project-index"));
        assert!(shell(".local/bin/x", "#!/usr/bin/env bash\n"));
        assert!(shell(".local/lib/x.sh", "f() { :; }\n"));
        assert!(!shell(".local/src/x/main.py", "#!/usr/bin/env python3\n"));
        assert!(!shell(".local/src/x/src/main.rs", "fn main() {}\n"));
    }

    #[test]
    fn a_command_is_a_file_right_in_bin_shared_hooks_or_lib_or_anywhere_in_src() {
        // ar-12479: #7562 deleted .config/shared-hooks/archive-stale-plans.sh, which the gate did not read.
        assert!(command(".local/bin/agentctl-inbox-triage"));
        assert!(command(".config/shared-hooks/archive-stale-plans.sh"));
        // ar-13155: #8026 deleted .local/lib/forge-pr.sh, which the gate did not read.
        assert!(command(".local/lib/forge-pr.sh"));
        // ar-13437: #8108 deleted .local/src/claude-recall/warm.sh, which the gate did not read.
        assert!(command(".local/src/claude-recall/warm.sh"));
        assert!(command(".local/src/installation_scripts/linux/x.sh"));
        assert!(!command(".local/src/docs/ci.md"));
        assert!(!command(".local/src/claude-recall/tests/x.sh"));
        assert!(!command(".config/shared-hooks/README.md"));
        assert!(!command(".config/shared-hooks/lib/x.sh"));
        assert!(!command(".local/bin/"));
        assert!(!command(".config/agentctl/agents/x.conf"));
    }
}
