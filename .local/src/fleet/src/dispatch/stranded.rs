//! A row adopt-prs filed for a stranded PR that merged since: promote closes it with the merge as proof and
//! starts nothing.

use super::closers::proven;
use super::feed::candidates_drop;
use super::promote::Row;
use super::promote_tags::words_of;
use super::sys;
use crate::queue::itemevent::chain_event;
use agent_core::md;
use fleet_base::ere::Ere;

/// The PR a row titled "land or close stranded PR <owner>/<repo>#<N>" names; the title is the row grammar's
/// (`agent_core::md`).
fn stranded_pr(line: &str) -> Option<String> {
    if !line.contains("land or close stranded PR ") {
        return None;
    }
    let words = words_of(line).replace('\n', " ");
    md::row_type_area(&words)?;
    let title = md::row_title(&words);
    let pr = Ere::new(
        "^land or close stranded PR ([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+)[[:space:]]*$",
    )
    .group(&title, 1);
    (!pr.is_empty()).then_some(pr)
}

/// Whether the row was closed: its PR reads merged on the forge and its merge commit is proven. ar-9348 was
/// promoted 3.5h after its PR merged, and a session started only to record it (ar-9574). Any other state, a read or
/// proof that fails, or a close the board refuses, leaves the row to promote, with a log line.
pub(super) fn closed(r: &Row, line: &str) -> bool {
    let Some(pr) = stranded_pr(line) else {
        return false;
    };
    let (project, key) = (&r.project, &r.key);
    let dir = sys::pr_dir(&pr, project);
    let jq = r#""\(.state) \(.mergeCommit.oid // "")""#;
    let info = sys::forge_pr(&["view", &pr, &dir, "state,mergeCommit", jq], false);
    let info = Some(info.out.trim()).filter(|t| info.ok() && !t.is_empty());
    let Some(info) = info else {
        sys::logline(&format!(
            "promote {project} {key}: its stranded PR {pr} could not be read, so it promotes"
        ));
        return false;
    };
    let (state, oid) = info.split_once(' ').unwrap_or((info, ""));
    if state != "MERGED" {
        return false;
    }
    let done = proven(&pr, &dir, oid).and_then(|_| {
        let proof = format!("pr:{pr} commit:{}", &oid[..oid.len().min(12)]);
        r.ptask(&["done", key, "--proof", &proof])
    });
    if let Err(why) = done {
        sys::logline(&format!("promote {project} {key}: its stranded PR {pr} reads merged, but its row did not close ({why}), so it promotes"));
        return false;
    }
    candidates_drop(project, &r.lane, key);
    sys::logline(&format!(
        "closed {project} {} row, its stranded PR already merged: {key} ({pr})",
        r.lane
    ));
    let flags = [
        ("--id", key.as_str()),
        ("--pr", &pr),
        ("--sha", oid),
        ("--by", sys::TOOL),
    ];
    let text = "row closed: stranded PR already merged";
    chain_event("land", "settled", project, text, &flags);
    // stderr, which every caller shows: a start drops promote's stdout, pull-after logs its stderr
    eprintln!("closed {project}: {key} (PR {pr} already merged, nothing to promote)");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_stranded_row_promotes_unless_its_pr_reads_merged() {
        let row = Row {
            project: "p".into(),
            lane: "agent".into(),
            key: "a-1".into(),
            ..Row::default()
        };
        const LINE: &str = "- [ ] chore(land): land or close stranded PR o/r#4 #high";
        let closed = |line: &str, rc: i32, view: &str| {
            let s = Script::new();
            s.ok("agent-core forge dir", "")
                .on("agent-core forge view", rc, view, "")
                .ok("logger", "");
            // A close is a notes call, which this script does not answer.
            let done = closed(&row, line);
            let said = ["forge view o/r#4", "could not be read", "reads merged, but"];
            (done, said.map(|n| s.count(n)))
        };
        assert_eq!(closed(LINE, 0, "OPEN \n"), (false, [1, 0, 0]));
        assert_eq!(closed(LINE, 0, "CLOSED \n"), (false, [1, 0, 0]));
        assert_eq!(closed(LINE, 0, ""), (false, [1, 1, 0]));
        assert_eq!(closed(LINE, 1, "MERGED abc\n"), (false, [1, 1, 0]));
        // Merged, with no checkout here to prove its commit in.
        assert_eq!(closed(LINE, 0, "MERGED abc\n"), (false, [1, 0, 1]));
        // NEGATIVE CONTROL: a row that only speaks of one is never looked up
        let other = "- [ ] fix(land): land or close stranded PR o/r#4 and its twin #high";
        assert_eq!(closed(other, 0, "OPEN \n"), (false, [0, 0, 0]));
    }
}
