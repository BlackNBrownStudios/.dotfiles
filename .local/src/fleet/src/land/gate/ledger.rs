//! The run ledger's row for a merged PR's repo, on the agent-runtime board's outbox. Neither
//! line fails the landing: the merge stands.

use std::process::{Command, Stdio};

use super::ctx::run;
use crate::land::plumb::lastline;

/// The `fix(ledger)` row's cause, ledger:<key>:unlisted, each byte notes' cause alphabet lacks as `_` and a `--` as
/// `-_`; the `:unlisted` end keeps one repo's cause from prefixing another's.
fn cause(key: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || "._/@-".contains(c);
    let c: String = key.chars().map(|c| if ok(c) { c } else { '_' }).collect();
    format!("ledger:{}:unlisted", c.replace("--", "-_"))
}

/// `notes ptask <board> --owner agent <args>`: its exit and the last line it printed, with the board's name.
fn ptask(args: &[&str]) -> (String, i32, String) {
    let board = String::from("agent-runtime");
    let mut cmd = Command::new("notes");
    cmd.args(["ptask", &board, "--owner", "agent"]).args(args);
    let (rc, out, err) = run(cmd.stdin(Stdio::null()));
    let why = lastline(if err.is_empty() { &out } else { &err }).to_string();
    (board, rc, why)
}

/// sync-prs read the merged PR's repo KEY, so a fix(ledger) row agent-land filed for it is done: retire it (notes keeps
/// a row in hand).
pub fn listed(key: &str) {
    let cause = cause(key);
    let (board, rc, why) = ptask(&[
        "retire",
        "--origin",
        "agent-land",
        "--within",
        &cause,
        "--keep",
    ]);
    if rc != 0 {
        eprintln!("prs: the {board} fix(ledger) row for {key} was not retired ({why})");
    }
}

/// The merged PR's repo KEY is in no `schedules-sync repos` list (sync-prs exit 3). Says so with the fix, and files it on
/// the outbox with its cause (notes exits 3 while that cause's row is open, so a second landing there files nothing new;
/// `listed` closes it once the store reads the repo).
pub fn unlisted(key: &str) {
    // The agent store (`.agent`) is not on the Forgejo host the exporter reads (its repo API and git answer 404 there;
    // the store remote is forge-primary) and has no workflows, so FORGEJO_REPOS cannot list it: the exporter would only
    // add a source that never answers (ar-7236). No row is filed for it; if the store moves onto that host, drop this
    // case and list it.
    if key.ends_with("/.agent") {
        eprintln!("prs: {key} is the agent store: no CI and off the exporter's forge, so no ledger row is filed");
        return;
    }
    eprintln!("prs: {key} is in no schedules-sync repos list, so the run ledger never reads it and fleet-bench's cleanup hold reads it as unread: add it to the exporter's FEED_REPOS or FORGEJO_REPOS (home-config apps/github-runner-exporter/deployment.yaml) if it runs CI, else to a prsOnly tracker in project-map.json");
    let row = format!("fix(ledger): {key} is in no schedules-sync repos list, so nothing guards its main after a cleanup merge: add it to the exporter's repo list (home-config apps/github-runner-exporter/deployment.yaml) if it runs CI, else a prsOnly tracker in project-map.json #high #size/s");
    let cause = cause(key);
    let args = [
        "add",
        "--why",
        "runtime-fault",
        &row,
        "--origin",
        "agent-land",
        "--cause",
        &cause,
    ];
    let (board, rc, why) = ptask(&args);
    match rc {
        0 | 4 => eprintln!("prs: filed on the {board} outbox"),
        3 => {
            eprintln!("prs: its row is already open on {board}, or the item that owns it holds it")
        }
        _ => eprintln!("prs: could not file it on {board} ({why})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_cause_keeps_to_notes_alphabet() {
        assert_eq!(cause("h.x/o/a b--c"), "ledger:h.x/o/a_b-_c:unlisted");
    }

    #[test]
    fn a_repo_the_ledger_reads_retires_its_row_and_one_it_does_not_files_it() {
        let s = Script::new();
        s.ok("notes ptask agent-runtime --owner agent ", "");
        listed("o/a");
        assert_eq!(
            s.log(),
            ["notes ptask agent-runtime --owner agent retire --origin agent-land --within ledger:o/a:unlisted --keep"]
        );
        unlisted("o/a");
        assert_eq!(s.count("--owner agent add --why runtime-fault fix(ledger): o/a is in no schedules-sync repos list"), 1);
        assert_eq!(
            s.count("--origin agent-land --cause ledger:o/a:unlisted"),
            1
        );
    }

    #[test]
    fn the_agent_store_files_no_row() {
        let s = Script::new();
        unlisted("o/.agent");
        assert!(s.log().is_empty());
    }
}
