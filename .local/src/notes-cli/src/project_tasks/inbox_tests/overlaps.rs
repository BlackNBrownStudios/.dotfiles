//! The filer reports a row that overlaps work a live queue item holds (ar-7421): on stderr for
//! agent-queue, and on the `added` event; the row files either way.

use super::*;
use std::os::unix::fs::PermissionsExt;

/// A stand-in agent-queue whose `overlaps` says item `phase-p2` holds every row it is asked about.
fn queue(v: &Vault) -> String {
    let bin = v.root.join("agent-queue");
    fs::write(
        &bin,
        "#!/bin/sh\n[ \"$1\" = overlaps ] || exit 2; shift\nfor a; do printf '%s\\tphase-p2\\tqueued\\t\\n' \"$a\"; done\n",
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    // Another test's fork can still hold the stub's write fd (ETXTBSY), and the overlap check
    // would read that as no answer.
    crate::config::test_exec_ready(&bin, &[]);
    bin.to_string_lossy().into_owned()
}

fn add(v: &Vault, w: &Writer, text: &str) -> i32 {
    intake::file(
        &v.p,
        &v.log,
        "scratch",
        text,
        &brief(),
        None,
        None,
        Lane::Agent,
        w,
        None,
    )
    .unwrap()
}

/// The `overlaps` of the last `added` event.
fn last_overlaps(v: &Vault) -> Option<String> {
    let ing = fs::read_to_string(crate::ingest::path(&v.p)).unwrap_or_default();
    let last = ing.lines().rev().find(|l| l.contains("\"added\""))?;
    let ev: serde_json::Value = serde_json::from_str(last).unwrap();
    ev["overlaps"].as_str().map(str::to_string)
}

#[test]
fn a_row_like_one_a_live_item_holds_records_the_overlap_and_still_files() {
    let v = vault("overlaps", "", "");
    let plain = Writer::human();
    let asks = Writer {
        queue: Some(queue(&v)),
        ..Writer::human()
    };
    let phase = "feat(hub): old tables back in the chain dropdowns; Projects chip restored beside In (P2) #size/s";
    assert_eq!(add(&v, &plain, phase), 0);
    // The vault's project has no id code, so the phase row takes the id it would have on a board.
    let sheet = v.root.join("projects/scratch/README.md");
    let text = fs::read_to_string(&sheet).unwrap();
    let row = text.lines().find(|l| l.contains("(P2)")).unwrap();
    fs::write(
        &sheet,
        text.replace(row, &format!("{row} <!-- id:sc-2 -->")),
    )
    .unwrap();
    assert_eq!(
        last_overlaps(&v),
        None,
        "a writer naming no queue asks none"
    );
    let rewrite = "feat(hub): Projects chip with agent+human rows per org, Board merged in, tables back in chain dropdowns #size/s";
    assert_eq!(add(&v, &asks, rewrite), 0);
    assert_eq!(last_overlaps(&v).as_deref(), Some("phase-p2"));
    // NEGATIVE CONTROL: unrelated words ask nothing and record nothing, though the queue would answer.
    assert_eq!(
        add(
            &v,
            &asks,
            "fix(ci): the nightly bats job reads its timings from the new runner #size/s"
        ),
        0
    );
    assert_eq!(last_overlaps(&v), None);
    // A queue that cannot be asked warns, and the row still files.
    let gone = Writer {
        queue: Some("/nonexistent/agent-queue".into()),
        ..Writer::human()
    };
    assert_eq!(
        add(
            &v,
            &gone,
            "feat(hub): the chain dropdowns show old tables and the Projects chip again #size/s"
        ),
        0
    );
    assert_eq!(last_overlaps(&v), None);
    let board = fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap();
    assert_eq!(board.matches("- [ ] feat(hub)").count(), 3, "{board}");
}
