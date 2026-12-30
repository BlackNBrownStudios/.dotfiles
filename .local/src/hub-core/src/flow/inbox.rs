//! Flow's waiting lines and triage controls, described once for both hubs. The review owns the
//! data; the task view selects the web's rows, and each hub keeps its own approvals and writers.

use std::collections::BTreeSet;

use crate::display::Shown;
use crate::intake_review::{Line, Review};
use crate::links::{Kind, Link};
use crate::table::Summary;
use crate::view::{Cell, Col, Ctl, Head, IntakeVerb, Part, Row, Run, Section, Table, Tone};

pub const ID: &str = "qi";
pub const HINT: &str = "search, or project:dotfiles source:red -owner:agent";

/// Why changing a kept answer is unavailable. Edit and Drop remain available on these lines.
pub fn unkept(l: &Line) -> Option<String> {
    if l.off {
        return Some(format!(
            "{}: no sweep reads it",
            l.held.as_ref().map_or("inbox off", |h| h.full())
        ));
    }
    l.hash
        .is_none()
        .then(|| "no kept answer yet: Propose keeps one".into())
}

/// The panel's lead: runner state, review verbs, project switches and partial read errors.
pub fn lead(r: &Review) -> Vec<Part> {
    let runner = r
        .runner_on
        .map_or(crate::reading::NOT_READ, |on| if on { "on" } else { "off" });
    let mut parts = vec![
        Part::Line {
            runs: vec![
                Run::new("runner", Tone::Dim),
                Run::link(
                    "inbox-triage",
                    Link::to(Kind::Runner, "inbox-triage").href(),
                ),
                Run::new(&format!(": {runner}"), Tone::Dim),
            ],
        },
        Part::Ctl(Ctl::new("inbox-review", "")),
    ];
    for (i, b) in r.inboxes.iter().enumerate() {
        parts.push(Part::Line {
            runs: vec![
                Run::new("#inbox/off:", Tone::Dim),
                Run::link(&b.project, Link::to(Kind::Project, &b.project).href()),
                Run::new(
                    if b.off { "off" } else { "on" },
                    Tone::warn_if(b.off, Tone::Dim),
                ),
            ],
        });
        parts.push(Part::Ctl(Ctl::new("inbox-switch", &i.to_string())));
    }
    if !r.inboxes.is_empty() {
        parts.push(Part::Line {
            runs: vec![Run::link(
                "every project in Flow, intake",
                Link::to(Kind::Section, "flow/gates").href(),
            )],
        });
    }
    parts.extend(r.errors.iter().map(|e| {
        Part::line(
            &format!("{}: {}", crate::reading::NOT_READ, e.full()),
            Tone::Bad,
        )
    }));
    parts
}

/// Rows in the caller's view order. Control targets index this same slice, never the whole feed.
pub fn table(
    lines: &[&Line],
    view: Option<Summary>,
    approved: &BTreeSet<String>,
    now: i64,
) -> Table {
    Table {
        pre: "i",
        id: ID,
        hint: HINT,
        view,
        cols: vec![
            Col::new("title", "line", false, 0).flex(24),
            Col::new("project", "project", false, 3).capped(16),
            Col::new("source", "source", false, 4).capped(10),
            Col::new("since", "age", true, 5),
            Col::new("hold", "why held", false, 2).capped(24),
            Col::new("answer", "kept answer", false, 1).grows(48, 64),
        ],
        rows: lines
            .iter()
            .enumerate()
            .map(|(i, l)| Row::of(cells(l, i, approved, now)))
            .collect(),
        empty: Some(Shown::note_kept(
            "Nothing waits in the outbox or a project's inbox.",
        )),
        ..Table::default()
    }
}

fn cells(l: &Line, i: usize, approved: &BTreeSet<String>, now: i64) -> Vec<Cell> {
    let mut title = Cell::new(l.text.full());
    let mut ctl = Ctl::new("inbox-approve", &i.to_string());
    ctl.count = Some(usize::from(
        l.hash.as_ref().is_some_and(|h| approved.contains(h)),
    ));
    title.ctl = Some(ctl);
    let mut from = Cell::new(&l.from);
    if l.owner.is_some() {
        from.href = Some(Link::to(Kind::Project, &l.from).href());
    } else {
        from.tone = Tone::Dim;
    }
    let says = unkept(l).unwrap_or_else(|| {
        l.says
            .as_ref()
            .map_or("no kept answer", |s| s.full())
            .to_string()
    });
    let mut answer = Cell::tone(&says, Tone::Dim);
    let mut ctl = Ctl::new("inbox-actions", &i.to_string());
    ctl.intake = controls(l);
    answer.ctl = Some(ctl);
    let age = l.since.map_or("-".into(), |s| {
        agent_core::fmt::age_min((now - s).max(0) as f64 / 60.0)
    });
    vec![
        title,
        from,
        Cell::new(&l.source),
        Cell::new(&age),
        Cell::tone(l.held.as_ref().map_or("", |h| h.full()), Tone::Warn),
        answer,
    ]
}

/// Terminal fold body and heading. The caller owns opening the fold and the selected row.
pub fn section(r: &Review, approved: &BTreeSet<String>, now: i64) -> Section {
    let mut parts = lead(r);
    parts.push(Part::Keys {
        keys: "I folds, m approves, a acts",
    });
    if r.lines.is_empty() {
        parts.push(Part::line(
            "Nothing waits in the outbox or a project's inbox.",
            Tone::Dim,
        ));
    } else {
        parts.push(Part::table(table(
            &r.lines.iter().collect::<Vec<_>>(),
            None,
            approved,
            now,
        )));
    }
    Section {
        id: "inbox",
        head: Some(Head {
            name: Shown::name("Inbox"),
            count: Some(format!(
                "{}, {} kept, {} approved",
                r.lines.len(),
                r.lines.iter().filter(|l| l.hash.is_some()).count(),
                approved.len()
            )),
            tone: Tone::Plain,
            says: None,
            fold: None,
        }),
        parts,
    }
}

/// Each line's triage verbs in display order. A disabled inbox still permits editing and dropping.
pub fn controls(l: &Line) -> Vec<IntakeVerb> {
    let why = unkept(l).as_deref().map(Shown::note_kept);
    let mut out: Vec<_> = [
        ("file", "File as..."),
        ("dup", "Dup of..."),
        ("skip", "Skip: why"),
        ("sheet", "To sheet"),
    ]
    .into_iter()
    .map(|(key, label)| IntakeVerb {
        key,
        label,
        off: why.clone(),
    })
    .collect();
    if l.owner.is_none() {
        out.push(IntakeVerb {
            key: "move",
            label: "Move to...",
            off: if l.off { why } else { None },
        });
    }
    out.extend(
        [("edit", "Edit"), ("drop", "Drop")]
            .into_iter()
            .map(|(key, label)| IntakeVerb {
                key,
                label,
                off: None,
            }),
    );
    out
}

#[cfg(test)]
mod tests;
