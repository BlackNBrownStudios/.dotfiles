//! The rows one runner alone may file past the evidence gate and the kind check, each by its own
//! `admission.json` row: shepherd's for a test red on several branches at once, and release-cut's
//! for the release PR its cut waits on. Both filing doors read this table ([`admits`] where the
//! runner files its own row, [`admits_line`] where inbox-triage files its outbox line), and
//! inbox-triage files such a line as written (triage/sweep.rs `mark_lines`), so no model retitles
//! or shelves it.

use crate::admission;

/// One runner's own row: who files it and the title it is told by. Change a title only with its
/// writer.
struct RunnerRow {
    /// The runner's `AGENTCTL_NAME`, which its outbox line carries as `#from/<runner>`.
    runner: &'static str,
    /// The admission row that lets it through.
    admission: &'static str,
    /// What the title starts with, lower-cased.
    head: &'static str,
    /// What the title also says, lower-cased; empty when the head is enough.
    says: &'static str,
}

const ROWS: [RunnerRow; 2] = [
    // fleet shepherd/shared.rs `file`: `fix(test): <test> red on several branches at once`
    RunnerRow {
        runner: "shepherd",
        admission: admission::GATE_SHARED_RED,
        head: "fix(test): ",
        says: "red on several branches at once",
    },
    // fleet release_cut/cut.rs `prepare_row`: `run(release): prepare <name> <version>: ...`
    RunnerRow {
        runner: "release-cut",
        admission: admission::GATE_RELEASE_PR,
        head: agent_core::md::RELEASE_PREPARE,
        says: "",
    },
];

/// Whether `row` is `runner`'s own row, its admission row on. The caller vouches for `runner`
/// (`Writer::files_runner_row`, or the line's tags in [`admits_line`]): a title alone claims
/// nothing.
pub(crate) fn admits(runner: &str, row: &str) -> bool {
    let title = title(row);
    ROWS.iter().any(|r| {
        r.runner == runner
            && title.starts_with(r.head)
            && title.contains(r.says)
            && admission::exempt(r.admission)
    })
}

/// Whether `row`, from outbox `line`, is the own row of the runner that wrote the line: every
/// `#from/` of the line names that runner, so a joined twin from any other writer claims nothing.
pub(crate) fn admits_line(line: &str, row: &str) -> bool {
    let froms: Vec<String> = crate::md::find_hashtags(line)
        .into_iter()
        .filter_map(|t| t.strip_prefix("from/").map(str::to_lowercase))
        .collect();
    froms
        .first()
        .is_some_and(|f| froms.iter().all(|o| o == f) && admits(f, row))
}

/// The words of a row or line from its title on, lower-cased: no checkbox, no leading tags.
fn title(row: &str) -> String {
    row.trim_start()
        .trim_start_matches("- [ ]")
        .split_whitespace()
        .skip_while(|w| w.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: &str = "- [ ] fix(test): a.b red on several branches at once #high #size/s";
    const PREPARE: &str = "- [ ] run(release): prepare game v1.2.0: open and land its release PR from develop to main, up to the owner's ship command; main is at 1.1.0 #size/s";

    #[test]
    fn a_runner_files_only_its_own_row() {
        assert!(admits("shepherd", RED));
        assert!(admits("release-cut", PREPARE));
        for (runner, row) in [
            ("release-cut", RED),
            ("shepherd", PREPARE),
            ("release-window", PREPARE),
            ("", PREPARE),
            ("shepherd", "fix(ci): a.b red on several branches at once"),
            ("shepherd", "fix(test): a.b red on main"),
            ("release-cut", "run(release): ship game v1.2.0"),
            ("release-cut", "run(release): prepare"),
            ("release-cut", "fix(release): prepare game v1.2.0"),
            (
                "release-cut",
                "chore(ui): x, then run(release): prepare game v1.2.0",
            ),
        ] {
            assert!(!admits(runner, row), "{runner}: {row}");
        }
    }

    #[test]
    fn a_line_is_a_runners_only_when_every_from_tag_names_it() {
        let line = "#agent #from/release-cut run(release): prepare game v1.2.0 #high";
        assert!(admits_line(line, PREPARE));
        assert!(admits_line(line, line), "its leading tags are no title");
        for other in [
            "#agent run(release): prepare game v1.2.0",
            "#agent #from/abcdef01 run(release): prepare game v1.2.0",
            "#agent #from/release-cut #from/abcdef01 run(release): prepare game v1.2.0",
        ] {
            assert!(!admits_line(other, PREPARE), "{other}");
        }
    }
}
