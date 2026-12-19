//! [`later_rows`] and [`waiting_rows`]: the feed's `later` and `waiting`, open rows that are off
//! the open version's board: aimed past its version, or held in the sheet's `## Waiting`.

use super::*;

/// The feed's `later` and `waiting` for one project dir, each read only when its flag
/// (`--later`, `--waiting`) asks for it and empty otherwise.
pub(super) fn off_board(
    (profile, project, dir, today): (&str, &str, &std::path::Path, chrono::NaiveDate),
    (with_later, with_waiting): (bool, bool),
) -> (Vec<FeedRow>, Vec<FeedRow>) {
    let read = |on: bool, rows: fn(&str, &str, &std::path::Path, chrono::NaiveDate) -> _| {
        if on {
            rows(profile, project, dir, today)
        } else {
            Vec::new()
        }
    };
    (
        read(with_later, later_rows),
        read(with_waiting, waiting_rows),
    )
}

/// The open task rows of one project dir aimed at a release past its open version, as feed rows whose `version` is the release each is aimed at. The feed's `rows` hold
/// the open version only, so the priority pass reads these beside them (why: `priority_pass` in
/// inbox-triage). Epics are left out, as the pass never asks one.
pub(super) fn later_rows(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
) -> Vec<FeedRow> {
    let mut out = Vec::new();
    let sheet = Lane::Human;
    if let Some((path, content, cur)) = read_sheet(dir) {
        let lines: Vec<&str> = content.lines().collect();
        for (n, l) in crate::sheet::later_rows(&content, cur) {
            if crate::epics::is_epic(l) {
                continue;
            }
            let v = crate::projects::version_or_default(crate::sheet::version_of(l, cur));
            let row = (n, l.trim_end(), md::brief_details(&lines, n - 1));
            out.push(row_of((profile, project, sheet, &v, &path), row, today));
        }
    }
    out
}

/// The open rows of one project dir's `## Waiting` ([`crate::sheet::waiting_rows`]), as feed rows
/// whose `section` is `waiting`: rows held off the board until their gates clear. `rows` never
/// holds them, so a reader that wants them asks for these by name.
pub(super) fn waiting_rows(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
) -> Vec<FeedRow> {
    let Some((path, content, cur)) = read_sheet(dir) else {
        return Vec::new();
    };
    let lines: Vec<&str> = content.lines().collect();
    crate::sheet::waiting_rows(&content)
        .into_iter()
        .map(|(n, l)| {
            let v = crate::projects::version_or_default(crate::sheet::version_of(l, cur));
            let row = (n, l.trim_end(), md::brief_details(&lines, n - 1));
            waits(row_of(
                (profile, project, Lane::Human, &v, &path),
                row,
                today,
            ))
        })
        .collect()
}

/// `r` marked as a `## Waiting` row: its `section` is `waiting`, whatever its line would sort
/// under on the board.
pub(super) fn waits(mut r: FeedRow) -> FeedRow {
    r.section = Some("waiting");
    r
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
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("README.md"),
            "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] human later #v0.4.0 <!-- id:dm-8 -->\n",
        )
        .unwrap();
        crate::agent_sheet::fixture::add_agent_rows(
            &dir,
            "- [ ] fix(a): open now <!-- id:dm-1 -->\n\
                 - [ ] fix(a): aimed later #v0.3.1 <!-- id:dm-2 -->\n\
                 - [ ] epic(a): a later epic #v0.3.1 <!-- id:dm-3 -->\n\
                 - [x] fix(a): closed later #v0.3.1 <!-- id:dm-4 pr:1 -->\n",
        );
        let today = chrono::Local::now().date_naive();
        let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
        assert!(rows.iter().all(|r| r.id.as_deref() != Some("dm-2")));
        let later = later_rows("bnb", "demo", &dir, today);
        let got: Vec<_> = (later.iter())
            .map(|r| (r.id.as_deref(), r.owner, r.version.as_deref()))
            .collect();
        // NEGATIVE CONTROL: dm-1 (open version), dm-3 (epic) and dm-4 (closed) stay out.
        assert_eq!(
            got,
            [
                (Some("dm-8"), Some("human"), Some("v0.4.0")),
                (Some("dm-2"), Some("agent"), Some("v0.3.1"))
            ],
            "{got:?}"
        );
        assert!(later.iter().all(|r| r.untriaged), "none carries a priority");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
