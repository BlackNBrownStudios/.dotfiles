//! [`open_parents`]: the parent ids each open row names in `#of/`, for the feed's `open_of`.

use crate::agent_sheet::Lane;
use crate::{project_tasks, sheet};
use std::fs;

/// The parent each open row of one project dir names in `#of/<id>` (lower-cased), on both
/// sheets and in any release: the feed's rows hold only the open version, but a row aimed at a
/// later one still holds its parent open (`settle_children`). An epic's verify names its epic
/// without being its child ([`crate::epics::is_epic_check`]), so it is left out.
pub(super) fn open_parents(dir: &std::path::Path) -> Vec<String> {
    [Lane::Human, Lane::Agent]
        .into_iter()
        .filter_map(|lane| project_tasks::task_sheet(&lane.dir(dir)))
        .filter_map(|path| fs::read_to_string(path).ok())
        .flat_map(|content| {
            sheet::open_rows(&content)
                .into_iter()
                .filter(|(_, l)| !crate::epics::is_epic_check(l))
                .filter_map(|(_, l)| crate::epics::parent_of(l))
                .map(|p| p.to_lowercase())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child aimed at a later release is not one of the feed's rows, yet it holds its parent open,
    /// so `open_of` reads it: dispatch ran ar-1836 empty twice while ar-5600 sat in #v0.3.1.
    #[test]
    fn open_parents_reads_every_release_and_leaves_closed_rows_and_epic_checks_out() {
        let dir = std::env::temp_dir().join(format!("notes-open-of-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("agent")).unwrap();
        std::fs::write(
            dir.join("README.md"),
            "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] human leaf #of/dm-9 <!-- id:dm-8 -->\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("agent/README.md"),
            "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
                 - [ ] fix(a): the parent <!-- id:dm-1 -->\n\
                 - [ ] fix(a): its later child #of/dm-1 #v0.3.1 <!-- id:dm-2 -->\n\
                 - [x] fix(a): a closed child #of/dm-3 <!-- id:dm-4 pr:1 -->\n\
                 - [ ] check(epics): verify dm-5 #of/dm-5 <!-- id:dm-6 -->\n",
        )
        .unwrap();
        let today = chrono::Local::now().date_naive();
        let (_, rows) = super::super::feed_for_dir("bnb", "demo", &dir, today);
        assert!(
            rows.iter().all(|r| r.id.as_deref() != Some("dm-2")),
            "the later child is out of the open release's rows"
        );
        let mut got = open_parents(&dir);
        got.sort();
        // NEGATIVE CONTROL: the closed child's dm-3 and the verify's dm-5 are no open parents.
        assert_eq!(got, ["dm-1", "dm-9"], "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
