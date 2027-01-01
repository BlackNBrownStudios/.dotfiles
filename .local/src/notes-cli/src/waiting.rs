//! The one count of what waits untriaged: the outbox's lines plus every sheet's `## Inbox`.
//!
//! `notes board --json` carries it as `.inbox`, and every other surface reads that: the Flow
//! rail, the Board footer, the Projects card, fleet-bench's inbox step. The inbox status page
//! (`status/inbox.md`) and `notes outbox show --json` count through the same functions, so no
//! surface has a count of its own. Captures (`captures/<day>.md`) and the reports folder are
//! not waiting lines and are not here.

use crate::agent_sheet::Lane;
use crate::sheet::{self, InboxLine};
use std::path::Path;

/// Where a waiting line sits.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Source {
    Outbox,
    Sheet,
}

/// The outbox's lines in `content`, a text that two lines share counted once: a line a session
/// filed twice waits once.
pub(crate) fn outbox_in(content: &str) -> Vec<InboxLine> {
    let mut seen = std::collections::HashSet::new();
    let mut lines = sheet::lines_in(content, crate::outbox::HEADING);
    lines.retain(|l| seen.insert(l.text.clone()));
    lines
}

/// The profile's outbox lines waiting, none when it has no outbox yet.
pub(crate) fn outbox(p: &crate::config::Profile) -> Vec<InboxLine> {
    crate::outbox::read(p)
        .map(|c| outbox_in(&c))
        .unwrap_or_default()
}

/// The lines in the `## Inbox` of the project dir's sheet.
pub(crate) fn sheet_lines(dir: &Path) -> Vec<InboxLine> {
    crate::project_tasks::task_sheet(dir)
        .and_then(|s| std::fs::read_to_string(s).ok())
        .map(|c| sheet::inbox_lines(&c))
        .unwrap_or_default()
}

/// One waiting line as `board --json` carries it.
#[derive(Debug, PartialEq, serde::Serialize)]
pub(crate) struct Line {
    pub source: Source,
    pub profile: String,
    /// The project whose sheet holds it; none for an outbox line, which no project has yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Who the sheet's inbox belongs to; none for an outbox line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<&'static str>,
    pub text: String,
    /// The line byte for byte, which `notes outbox move|drop` and the triager's kept answers name
    /// it by.
    pub raw: String,
    /// The queue item whose row the line becomes, its last `item: <slug>` detail: until triage files
    /// and links it, this line is the only record that the item gets a row (`agent-queue gate`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

/// The slug in a line's last `item: <slug>` detail, the one triage links its row to.
fn item_of(l: &InboxLine) -> Option<String> {
    let named = l.details.iter().rev();
    named
        .filter_map(|d| d.strip_prefix("item: "))
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
}

/// One sheet's waiting count.
#[derive(Debug, PartialEq, serde::Serialize)]
pub(crate) struct Sheet {
    pub profile: String,
    pub project: String,
    pub owner: &'static str,
    pub count: usize,
}

/// Everything waiting, across every profile and project: `total` is the number every surface
/// shows, `outbox` plus `sheets`; `projects` has one entry per sheet that holds a line, and
/// `lines` each line with its source, for a surface that lists them.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub(crate) struct Waiting {
    pub total: usize,
    pub outbox: usize,
    pub sheets: usize,
    pub projects: Vec<Sheet>,
    pub lines: Vec<Line>,
}

impl Waiting {
    /// Add the profile's outbox lines. The outbox is one file every profile resolves
    /// (`config.rs`, cross-org), so a text an earlier profile added waits once, not once per profile.
    pub(crate) fn add_outbox(&mut self, profile: &str, mut lines: Vec<InboxLine>) {
        let have: std::collections::HashSet<&str> = (self.lines.iter())
            .filter(|l| l.source == Source::Outbox)
            .map(|l| l.text.as_str())
            .collect();
        lines.retain(|l| !have.contains(l.text.as_str()));
        self.outbox += lines.len();
        self.total += lines.len();
        self.lines.extend(lines.into_iter().map(|l| Line {
            source: Source::Outbox,
            profile: profile.to_string(),
            project: None,
            owner: None,
            item: item_of(&l),
            text: l.text,
            raw: l.raw,
        }));
    }

    /// Add one project sheet's lines.
    pub(crate) fn add_sheet(
        &mut self,
        (profile, project): (&str, &str),
        owner: Lane,
        lines: Vec<InboxLine>,
    ) {
        if lines.is_empty() {
            return;
        }
        self.sheets += lines.len();
        self.total += lines.len();
        self.projects.push(Sheet {
            profile: profile.to_string(),
            project: project.to_string(),
            owner: owner.name(),
            count: lines.len(),
        });
        self.lines.extend(lines.into_iter().map(|l| Line {
            source: Source::Sheet,
            profile: profile.to_string(),
            project: Some(project.to_string()),
            owner: Some(owner.name()),
            item: item_of(&l),
            text: l.text,
            raw: l.raw,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str) -> InboxLine {
        InboxLine {
            line: 1,
            raw: t.into(),
            text: t.into(),
            details: vec![],
            last: 1,
        }
    }

    #[test]
    fn a_text_filed_twice_in_the_outbox_waits_once() {
        let got = outbox_in("# Outbox\n\n## Outbox\n- same\n- other\n- same\n");
        let texts: Vec<&str> = got.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["same", "other"]);
    }

    #[test]
    fn the_total_is_the_outbox_plus_every_sheet_and_nothing_else() {
        let mut w = Waiting::default();
        w.add_outbox("a", vec![line("x"), line("y")]);
        w.add_sheet(("a", "p"), Lane::Human, vec![line("z")]);
        w.add_sheet(("a", "q"), Lane::Agent, vec![]);
        assert_eq!((w.total, w.outbox, w.sheets), (3, 2, 1));
        assert_eq!(w.projects.len(), 1, "a sheet with no line is no entry");
        assert_eq!(w.lines.len(), w.total, "every counted line is listed");
        let sources: Vec<Source> = w.lines.iter().map(|l| l.source).collect();
        assert_eq!(sources, [Source::Outbox, Source::Outbox, Source::Sheet]);
    }

    #[test]
    fn a_line_says_which_queue_item_its_row_is_for() {
        let mut w = Waiting::default();
        let of = |t: &str, d: &[&str]| InboxLine {
            details: d.iter().map(|d| d.to_string()).collect(),
            ..line(t)
        };
        // The brief may quote an item: line of its own; the last one is the writer's.
        let named = of("x", &["item: quoted", "goal: y", "item: step-2"]);
        w.add_outbox("a", vec![named, of("z", &["goal: y"])]);
        let items: Vec<Option<&str>> = w.lines.iter().map(|l| l.item.as_deref()).collect();
        assert_eq!(items, [Some("step-2"), None]);
    }

    #[test]
    fn one_outbox_read_through_two_profiles_waits_once() {
        let mut w = Waiting::default();
        w.add_outbox("a", vec![line("x"), line("y")]);
        w.add_outbox("b", vec![line("x"), line("y")]);
        assert_eq!((w.total, w.outbox, w.lines.len()), (2, 2, 2));
        // NEGATIVE CONTROL: a text the first profile did not add still counts
        w.add_outbox("b", vec![line("z")]);
        assert_eq!((w.total, w.outbox), (3, 3));
    }
}
