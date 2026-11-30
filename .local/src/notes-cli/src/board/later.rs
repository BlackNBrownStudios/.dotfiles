//! [`later_rows`]: the feed's `later`, each sheet's open rows aimed past its open version.

use super::*;

/// The open task rows of one project dir aimed at a release past its open version, on both
/// sheets, as feed rows whose `version` is the release each is aimed at. The feed's `rows` hold
/// the open version only, so a reader that must see every open row (the priority pass) reads
/// these beside them: a row filed into a later release otherwise surfaces untriaged the day its
/// release opens (20 rows at the v0.5.8 roll, 2026-11-30, ar-6525). Epics are left out, as the
/// pass never asks one.
pub(super) fn later_rows(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
) -> Vec<FeedRow> {
    let mut out = Vec::new();
    for (lane, name) in [(Lane::Human, "human"), (Lane::Agent, "agent")] {
        let ldir = lane.dir(dir);
        let Some(path) = project_tasks::task_sheet(&ldir) else {
            continue;
        };
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let cur = project_tasks::open_version_for(&ldir);
        let lines: Vec<&str> = content.lines().collect();
        for (n, l) in crate::sheet::open_rows(&content) {
            if !crate::sheet::is_later(l, cur) || crate::epics::is_epic(l) {
                continue;
            }
            let v = crate::projects::version_or_default(crate::sheet::version_of(l, cur));
            let o = Origin {
                profile,
                project: Some(project),
                lane: name,
                version: Some(&v),
                game: None,
                sheet: &path,
                sheet_row: true,
                aim: None,
            };
            let row = (n, l.trim_end());
            out.push(feed_row(&o, row, md::brief_details(&lines, n - 1), today));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row aimed at a later release is out of `rows` and in `later`, with its own release;
    /// an open-version row, a later epic and a closed later row are not.
    #[test]
    fn later_rows_holds_only_open_tasks_past_the_open_version() {
        let dir = std::env::temp_dir().join(format!("notes-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("agent")).unwrap();
        std::fs::write(
            dir.join("README.md"),
            "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] human later #v0.4.0 <!-- id:dm-8 -->\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("agent/README.md"),
            "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
                 - [ ] fix(a): open now <!-- id:dm-1 -->\n\
                 - [ ] fix(a): aimed later #v0.3.1 <!-- id:dm-2 -->\n\
                 - [ ] epic(a): a later epic #v0.3.1 <!-- id:dm-3 -->\n\
                 - [x] fix(a): closed later #v0.3.1 <!-- id:dm-4 pr:1 -->\n",
        )
        .unwrap();
        let today = chrono::Local::now().date_naive();
        let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
        assert!(rows.iter().all(|r| r.id.as_deref() != Some("dm-2")));
        let later = later_rows("bnb", "demo", &dir, today);
        let got: Vec<_> = (later.iter())
            .map(|r| (r.id.as_deref(), r.lane, r.version.as_deref()))
            .collect();
        // NEGATIVE CONTROL: dm-1 (open version), dm-3 (epic) and dm-4 (closed) stay out.
        assert_eq!(
            got,
            [
                (Some("dm-8"), "human", Some("v0.4.0")),
                (Some("dm-2"), "agent", Some("v0.3.1"))
            ],
            "{got:?}"
        );
        assert!(later.iter().all(|r| r.untriaged), "none carries a priority");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
