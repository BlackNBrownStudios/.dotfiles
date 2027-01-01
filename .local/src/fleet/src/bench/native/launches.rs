//! The headless launch scan: each line under a tree that starts a model outside agentctl-run, held
//! against PIPELINES.md's "Model calls outside agentctl-run" table. `ledger --launches`, `--unlisted`
//! and `--check` read it, and runner_contract.bats calls `ledger --launches`, so there is one scan.

use super::conf;
use super::io;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Stdio;

/// One headless model call: a print-mode CLI, or a request to a chat endpoint.
const LAUNCH: &str = r#"\b(claude|claude_bin)\b[^|#]* (-p|--print)( |$|")|\bopencode run\b|\bagy\b[^|#]* -p( |$|")|\b(codex|codex_bin)\b[^|#]* exec( |$|")|[A-Za-z0-9_}]/(v1/)?chat/completions|[A-Za-z0-9_}]/v1/messages\b|[A-Za-z0-9_}]/(v1/)?systemone\b|"model"[[:space:]]*:[^|#]*"messages"[[:space:]]*:[[:space:]]*\["#;
const SECTION: &str = "## Model calls outside agentctl-run";

/// `<path>:<line>:<text>` per launch line under each directory that exists. Comment and echo lines,
/// docs, yaml and tests are not call sites, and agentctl-run's harnesses (fleet/src/run/harness) are the launcher itself. git grep
/// honours .gitignore, so build output is never read; it works on a plain directory too.
pub(super) fn headless(dirs: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for d in dirs.iter().filter(|d| Path::new(d).is_dir()) {
        let Ok(out) = fleet_base::output(
            agent_core::forge::remote::git_cmd(
                "",
                &["grep", "--no-index", "--exclude-standard", "-nIiP", LAUNCH],
            )
            .args(["--", ".", ":!*.md", ":!*.yaml", ":!*.yml", ":!tests/**"])
            .arg(":!**/tests/**")
            .current_dir(d)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
        ) else {
            io::say(&format!(
                "cannot scan {d} for launches: git grep did not run"
            ));
            continue;
        };
        let base = d.strip_suffix('/').unwrap_or(d);
        found.extend(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| format!("{base}/{l}"))
                .filter(|l| !quiet(l) && !l.contains("/fleet/src/run/harness/")),
        );
    }
    found
}

/// A hit whose own line is a comment or an echo.
fn quiet(hit: &str) -> bool {
    let mut parts = hit.splitn(3, ':');
    let (Some(_), Some(n), Some(text)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let text = text.trim_start();
    agent_core::digits(n) && (text.starts_with('#') || text.starts_with("echo "))
}

/// Each file under LEDGER_SRC with a headless launch line, once, sorted.
pub(super) fn files() -> BTreeSet<String> {
    let src: Vec<String> = conf::get("LEDGER_SRC").split(':').map(io::s).collect();
    headless(&src)
        .iter()
        .filter_map(|l| l.split(':').next().map(io::s))
        .collect()
}

/// The file each row of the launch table names: the first backticked word of its File cell. None when
/// the text has no such table.
fn rows(text: &str) -> Option<BTreeSet<String>> {
    let (mut on, mut found, mut rows) = (false, false, BTreeSet::new());
    for l in text.lines() {
        if l.starts_with("## ") {
            on = l.starts_with(SECTION);
            found |= on;
        } else if let Some(cell) = l.strip_prefix("| `").filter(|_| on) {
            rows.insert(io::s(cell.split('`').next().unwrap_or("")));
        }
    }
    found.then_some(rows)
}

/// One line per launch file with no row (by file name, or for a lib of a tool folder,
/// `.local/src/<tool>/lib/`, by the tool's name) and per row no launch file has.
fn drift(rows: &BTreeSet<String>, files: &BTreeSet<String>) -> Vec<String> {
    let (mut seen, mut lines) = (BTreeSet::new(), Vec::new());
    for f in files {
        let names = [
            Some(f.rsplit('/').next().unwrap_or(f)),
            f.split_once("/.local/src/")
                .and_then(|(_, rest)| rest.split_once('/'))
                .filter(|(tool, rest)| !tool.is_empty() && rest.starts_with("lib/"))
                .map(|(tool, _)| tool),
        ];
        if !names.iter().flatten().any(|n| rows.contains(*n)) {
            lines.push(format!("launch with no PIPELINES.md row: {f}"));
        }
        seen.extend(names.into_iter().flatten());
    }
    lines.extend(
        rows.iter()
            .filter(|r| !r.is_empty() && !seen.contains(r.as_str()))
            .map(|r| format!("PIPELINES.md row with no launch: {r}")),
    );
    lines
}

/// The drift lines on stdout: 1 on any, 2 (said) with no table. The rows are the per-file allowlist of
/// launches outside agentctl-run.
pub(super) fn unlisted(files: &BTreeSet<String>) -> i32 {
    let table = conf::get("LEDGER_PIPELINES");
    let Ok(text) = crate::outcomes::read(Path::new(&table)) else {
        io::say(&format!("no launch table: cannot read {table}"));
        return 2;
    };
    let Some(rows) = rows(&text) else {
        io::say(&format!(
            "no launch table: {table} has no '{SECTION}' section"
        ));
        return 2;
    };
    let lines = drift(&rows, files);
    lines.iter().for_each(|l| io::out(&format!("{l}\n")));
    i32::from(!lines.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(io::s).collect()
    }

    #[test]
    fn a_launch_is_listed_by_its_file_or_its_tool_and_a_dead_row_is_named() {
        let files = set(&[
            "/x/.local/bin/ask",
            "/x/.local/src/tool/lib/run.sh",
            "/x/new",
        ]);
        assert_eq!(
            drift(&set(&["ask", "tool", "gone"]), &files),
            [
                "launch with no PIPELINES.md row: /x/new",
                "PIPELINES.md row with no launch: gone"
            ]
        );
        assert!(drift(&set(&["ask", "run.sh", "new"]), &files).is_empty());
    }

    #[test]
    fn the_table_is_its_own_section_alone() {
        let text = "## A\n| `no` | x |\n## Model calls outside agentctl-run (all)\n| File | b |\n| `yes` and `more` | x |\n## B\n| `no2` |\n";
        assert_eq!(rows(text), Some(set(&["yes"])));
        assert_eq!(rows("## A\n| `no` |\n"), None);
    }

    #[test]
    fn a_comment_or_an_echo_is_no_call_site() {
        // spelled in two parts, so the scan does not read this file as a launch
        let call = ["claude", "-p"].join(" ");
        assert!(quiet(&format!("/a/b:12:  # {call}")));
        assert!(quiet(&format!("/a/b:12:echo {call}")));
        assert!(!quiet(&format!("/a/b:12:{call} # x")));
    }

    #[test]
    fn the_scan_reads_no_launch_in_its_own_sources() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/bench/native");
        assert_eq!(headless(&[dir.to_string()]), Vec::<String>::new());
    }
}
