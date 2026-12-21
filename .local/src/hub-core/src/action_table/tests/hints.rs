//! The hint scan: a hub-core hint that tells the human to run a control needs a row.

use super::*;

/// The CLI verbs that change something and that the human may be told to run: a hint naming
/// one needs a row in [`table`] (its `cli`) or an entry in `PENDING`. A tool or verb the human
/// is newly handed is added here. Reads (`show`, `list`, `logs`, `status`) are not controls.
const CONTROLS: &[&str] = &[
    "agent-ask batch",
    "agent-hold set",
    "agent-hold release",
    "agentctl budget",
    "agentctl start",
    "agentctl stop",
    "agentctl restart",
    "agentctl reload",
    "fleet-dispatch run",
    "fleet-dispatch start",
    "fleet-dispatch reap",
    "fleet-dispatch restore",
    "fleet-shepherd run",
    "fleet-shepherd skip",
    "fleet-shepherd say",
    "watch-companion-loop recheck",
    "watch-companion-loop resolve",
    "watch-companion-loop quarantine",
    "watch-companion-loop run",
    "agent-notify flush",
    "session-snapshot down",
    "session-snapshot up",
    "fleet-sessions label",
    "fleet-sessions mark",
    "fleet-sessions escalate",
    "fleet-lease renew",
    "agent-queue add",
    "notes projects --commit",
    "notes projects --stage ",
    "notes projects --target",
    "notes projects --release",
    "settings promote",
    "agent-queue cancel",
    "agent-queue bump",
    "claude-acct park",
    "claude-acct unpark",
    "claude-acct move",
    "sessions resume",
    "notes inbox add",
    "notes backlog --add",
    "notes zettel new",
    "notes meeting new",
    "notes focus start",
    "notes focus mv",
    "notes focus ingest",
    "agentctl-inbox-triage --dry-run",
    "agentctl-inbox-triage --change",
    "agentctl-inbox-triage apply",
    "notes outbox move",
    "notes outbox drop",
    "notes outbox edit",
    "notes outbox restore",
    "notes ptask inbox edit",
    "notes ptask inbox restore",
];

/// The controls a hint still names with no row, each with the phase of the agent-web epic
/// (`~/.agent/plans/_live/pasted-content-id-3a2d-s-ctrl-o-purrfect-peach.md`) whose row
/// replaces the hint. A phase deletes its entries when it lands; the test also fails on an
/// entry no hint names any more.
const PENDING: &[(&str, &str)] = &[];

/// The controls the live (non-test, non-comment) string lines of `src` name.
fn hints(src: &str) -> Vec<&'static str> {
    let live = src.split("#[cfg(test)]\nmod ").next().unwrap_or(src);
    let mut out = Vec::new();
    for line in live.lines().map(str::trim) {
        if line.starts_with("//") || !line.contains('"') {
            continue;
        }
        out.extend(CONTROLS.iter().filter(|c| line.contains(*c)));
    }
    out
}

fn sources(dir: &std::path::Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() && name != "tests" {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") && name != "tests.rs" {
            out.push(std::fs::read_to_string(&p).unwrap());
        }
    }
}

#[test]
fn the_hint_scan_reads_live_strings_only() {
    let src = "let a = \"Run agent-ask batch --take\";\n// \"agent-hold release x\"\nlet b = 1;\n#[cfg(test)]\nmod tests { \"agentctl budget\" }\n";
    assert_eq!(hints(src), ["agent-ask batch"]);
    assert!(hints("let c = \"agent-queue show x\";").is_empty());
}

#[test]
fn every_hint_that_names_a_cli_has_a_row() {
    let mut files = Vec::new();
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let named: std::collections::BTreeSet<&str> = files.iter().flat_map(|f| hints(f)).collect();
    let rows: Vec<&str> = table().iter().flat_map(|d| d.cli.iter().copied()).collect();
    let unowned: Vec<&&str> = named
        .iter()
        .filter(|c| !rows.contains(c) && !PENDING.iter().any(|(p, _)| p == *c))
        .collect();
    assert!(
        unowned.is_empty(),
        "a hint tells the human to run {unowned:?}, which has no row in action_table::table: add the row and its button (dashboards.md rule 7)"
    );
    for (p, phase) in PENDING {
        assert!(
            named.contains(p),
            "PENDING names `{p}` ({phase}) but no hint does: delete the entry"
        );
        assert!(
            !rows.contains(p),
            "`{p}` has a row now: delete its PENDING entry"
        );
    }
}
