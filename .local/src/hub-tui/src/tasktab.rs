//! The rows under the Projects tab (projtab.rs): one project's rows, or every project's (the
//! All entry), as `notes board --json` prints them, read through `hub_core::sheet_view::feed`,
//! the same feed and writes as agent-web's Projects tab. They are one table on `DataTable`, in
//! the sheet's order: each section (Epics, Now, Next up, Board, Backlog, then Done, newest
//! first) named on its first row, with a WHEN column (`Row::when`: the queue state and
//! forecast day, or a closed row's day and PR); a closed row is read-only. The text wraps so a row shows
//! whole; All names each profile's open Focus count, whose rows are the Daily tab's
//! (focustab.rs).
//!
//! j/k pick a row, `/` searches (`owner:agent`, `-tag:ai`), `f` steps the chip, `S` flips the sort,
//! Esc clears the view. A row's own keys come first: a, s, d/D, x/X, m, e, t/T, + and - add,
//! start, finish, drop (with why, or the id it duplicates), move (to a project or a version),
//! edit, tag and untag, and step a row a release sooner or later through `notes ptask --exact`,
//! so `c` sorts here where DataTable's `s` would, and Esc clears where its `x` would. `o` opens
//! the sheet at the row. This file writes nothing: it hands the app a `tasks::Write`, and a row
//! edited since the read fails in `notes` and the page re-reads.

use agent_core::board_count::STARTED;
use hub_core::table::View;
use hub_core::tasks::{self, Feed, Row, Verb, Write};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, wrap, Cell, Table};
use crate::fmt::{heading, run_said, Palette};

/// What a key on the rows asks the app to do.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Not one of the tab's own keys.
    Pass,
    /// Handled here: a move, a prompt keystroke, a refusal.
    Done,
    /// Run this write; it has passed `tasks::argv` already.
    Write(String, Write),
    /// Open this sheet at this line in an editor.
    Open(String, usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Add,
    Proof,
    Unverified,
    Why,
    Dup,
    Move,
    Edit,
    Tag,
    Untag,
    Priority,
}

/// A line being typed at the status line, and the row it is about.
#[derive(Debug)]
pub struct Prompt {
    pub kind: Kind,
    pub text: String,
    pub row: Row,
}

/// The table's columns, in `tasks::Row`'s COLUMNS order so the sort mark lands on its header.
/// The row's whole text is the preview's, under the rows.
const HEADER: [&str; 15] = [
    "SECTION", "TYPE", "AREA", "TITLE", "EPIC", "PRIORITY", "STATE", "WHEN", "PROJECT", "OWNER",
    "ID", "VERSION", "SIZE", "TIER", "SINCE",
];

/// What a key that writes or opens a row says on a Needs you row, which is on no sheet.
const NEED: &str = "this waits on you: answer it on Home";

#[derive(Debug, Default)]
pub struct TaskView {
    /// The search, chip and sort over the rows, and the selection, an index into `shown`.
    pub table: DataTable,
    /// One project's rows, as (profile, project); None shows every project's.
    pub project: Option<(String, String)>,
    pub prompt: Option<Prompt>,
    /// The write now running, as "done in bnb/demo".
    pub running: Option<String>,
    /// The last write's answer: notes' output, or why it failed.
    pub said: Option<Result<String, String>>,
}

/// A row's `profile/project`, as a write's label says it.
fn group(r: &Row) -> String {
    format!(
        "{}/{}",
        r.wire.profile,
        r.wire.project.as_deref().unwrap_or_default()
    )
}

/// The rows of the project in view before the search and the chip: open by section and rank,
/// then the closed ones by day.
fn scoped<'a>(f: &'a Feed, v: &TaskView) -> Vec<&'a Row> {
    f.board_rows(scope(v))
}

/// The view's project as the (profile, project) the feed scopes by, None for every project.
fn scope(v: &TaskView) -> Option<(&str, &str)> {
    v.project
        .as_ref()
        .map(|(profile, project)| (profile.as_str(), project.as_str()))
}

/// The rows the view keeps, in the table's order: what j/k move over.
pub fn shown<'a>(f: &'a Feed, v: &TaskView) -> Vec<&'a Row> {
    let rows = scoped(f, v);
    v.table.view.apply(&rows).into_iter().copied().collect()
}

/// A write on a row, or None for a row with no project (the feed has none).
fn on(r: &Row, verb: Verb) -> Option<Write> {
    Some(Write {
        profile: r.wire.profile.clone(),
        project: r.wire.project.clone()?,
        owner: r.who().to_string(),
        verb,
    })
}

impl TaskView {
    /// A line is being typed, a prompt's or the search: every key is text.
    pub fn typing(&self) -> bool {
        self.prompt.is_some() || self.table.typing.is_some()
    }

    pub fn selected<'a>(&self, f: &'a Feed) -> Option<&'a Row> {
        shown(f, self).get(self.table.sel).copied()
    }

    /// A new read keeps the selection on the same line when it is still open.
    pub fn reselect(&mut self, was: Option<Row>, f: &Feed) {
        let rows = shown(f, self);
        self.table.reselect(&rows, was, |r, w| {
            r.wire.sheet == w.wire.sheet && r.wire.raw == w.wire.raw
        });
    }

    /// The selected row when it can be written, else why not (said on the status line).
    fn target(&mut self, f: &Feed) -> Option<Row> {
        let why = match self.selected(f) {
            _ if self.running.is_some() => "a write is still running",
            None => "no row selected",
            Some(r) if r.need.is_some() => NEED,
            Some(r) if r.wire.state == "done" => "a closed row: o opens it on its sheet",
            Some(r) => {
                self.said = None;
                return Some(r.clone());
            }
        };
        self.said = Some(Err(why.into()));
        None
    }

    /// Check a write the way `notes` will be asked it, so a refusal shows before anything runs.
    fn ask(&mut self, label: String, w: Option<Write>) -> Ask {
        let Some(w) = w else { return Ask::Done };
        match tasks::argv(&w) {
            Ok(_) => Ask::Write(label, w),
            Err(e) => {
                self.said = Some(Err(e));
                Ask::Done
            }
        }
    }

    fn submit(&mut self, p: Prompt) -> Ask {
        let r = p.row;
        let (at, raw) = (group(&r), &r.wire.raw);
        let (label, verb) = match p.kind {
            Kind::Add => (
                format!("add to {at} ({})", r.who()),
                Verb::Add {
                    text: p.text,
                    priority: agent_core::priority::row_default().into(),
                    to: None,
                },
            ),
            Kind::Move => {
                // Words: a vX.Y.Z is the version, anything else the project; `notes` checks both.
                let (mut project, mut to) = (None, None);
                for word in p.text.split_whitespace() {
                    let slot = if word.starts_with('v')
                        && word[1..].starts_with(|c: char| c.is_ascii_digit())
                    {
                        &mut to
                    } else {
                        &mut project
                    };
                    *slot = Some(word.to_string());
                }
                (format!("move in {at}"), Verb::moved(raw, project, to))
            }
            Kind::Edit => (format!("edit in {at}"), Verb::new_text(raw, &p.text)),
            Kind::Priority => match tasks::set_priority(raw, &p.text) {
                Some(verb) => (format!("priority in {at}"), verb),
                None => {
                    self.said = Some(Err(tasks::NOT_A_PRIORITY.into()));
                    return Ask::Done;
                }
            },
            Kind::Tag | Kind::Untag => {
                let tags: Vec<String> = p.text.split_whitespace().map(str::to_string).collect();
                let (add, remove) = if p.kind == Kind::Tag {
                    (tags, vec![])
                } else {
                    (vec![], tags)
                };
                (
                    format!("tag in {at}"),
                    Verb::Tag {
                        raw: raw.clone(),
                        add,
                        remove,
                    },
                )
            }
            Kind::Proof | Kind::Unverified => {
                let (proof, unverified) = if p.kind == Kind::Proof {
                    (Some(p.text), None)
                } else {
                    (None, Some(p.text))
                };
                (
                    format!("done in {at}"),
                    Verb::Done {
                        raw: raw.clone(),
                        proof,
                        unverified,
                    },
                )
            }
            Kind::Why | Kind::Dup => {
                let (why, dup) = if p.kind == Kind::Why {
                    (Some(p.text), None)
                } else {
                    (None, Some(p.text))
                };
                (
                    format!("drop in {at}"),
                    Verb::Drop {
                        raw: raw.clone(),
                        why,
                        dup,
                    },
                )
            }
        };
        self.ask(label, on(&r, verb))
    }

    /// The table's `s`, which is Start here; past HEADER are terms with no column to mark.
    fn next_sort(&mut self) {
        self.table.key::<Row>(KeyCode::Char('s'));
        while (self.table.mark::<Row>()).is_some_and(|(at, _)| at >= HEADER.len()) {
            self.table.key::<Row>(KeyCode::Char('s'));
        }
    }

    /// `page` is the body's height, for PgUp/PgDn.
    pub fn key(&mut self, k: KeyEvent, f: Option<&Feed>, page: usize) -> Ask {
        if self.prompt.is_some() {
            return self.prompt_key(k);
        }
        if self.table.typing.is_some() {
            self.table.key::<Row>(k.code);
            return Ask::Done;
        }
        let Some(f) = f else { return Ask::Pass };
        if self.table.moves(k, shown(f, self).len(), page) {
            return Ask::Done;
        }
        self.row_key(k, f)
    }

    /// The keys that act on the rows: cycle, sort, clear, start, shift a release, open.
    fn row_key(&mut self, k: KeyEvent, f: &Feed) -> Ask {
        match k.code {
            KeyCode::Char('f') => {
                let rows = scoped(f, self);
                self.table.view.cycle_shown(&rows);
            }
            KeyCode::Char('/' | 'S') => {
                self.table.key::<Row>(k.code);
            }
            KeyCode::Char('c') => self.next_sort(),
            KeyCode::Esc => {
                self.table.clear();
                self.said = None;
            }
            KeyCode::Char('s') => {
                if let Some(r) = self.target(f) {
                    let label = format!("start in {}", group(&r));
                    let raw = r.wire.raw.clone();
                    return self.ask(label, on(&r, Verb::Start { raw }));
                }
            }
            KeyCode::Char(c @ ('+' | '-')) => {
                if let Some(r) = self.target(f) {
                    let raw = r.wire.raw.clone();
                    let (word, verb) = if c == '+' {
                        ("sooner", Verb::Promote { raw })
                    } else {
                        ("later", Verb::Demote { raw })
                    };
                    return self.ask(format!("a release {word} in {}", group(&r)), on(&r, verb));
                }
            }
            KeyCode::Char('o') => {
                return match self.selected(f) {
                    Some(r) if r.need.is_some() => {
                        self.said = Some(Err(NEED.into()));
                        Ask::Done
                    }
                    Some(r) => Ask::Open(r.wire.sheet.clone(), r.wire.line),
                    None => Ask::Done,
                };
            }
            _ => return self.prompt_open_key(k, f),
        }
        Ask::Done
    }

    /// With a prompt open every key is its: Enter submits, Esc drops it.
    fn prompt_key(&mut self, k: KeyEvent) -> Ask {
        let Some(p) = self.prompt.as_mut() else {
            return Ask::Pass;
        };
        match k.code {
            KeyCode::Enter => {
                return match self.prompt.take() {
                    Some(p) => self.submit(p),
                    None => Ask::Pass,
                };
            }
            KeyCode::Esc => self.prompt = None,
            KeyCode::Backspace => {
                p.text.pop();
            }
            KeyCode::Char(c) => p.text.push(c),
            _ => {}
        }
        Ask::Done
    }

    /// The keys that open a prompt on the selected row.
    fn prompt_open_key(&mut self, k: KeyEvent, f: &Feed) -> Ask {
        let prompt = |kind, row| {
            Some(Prompt {
                kind,
                text: String::new(),
                row,
            })
        };
        match k.code {
            KeyCode::Char('a') => {
                if let Some(r) = self.target(f) {
                    self.prompt = prompt(Kind::Add, r);
                }
            }
            KeyCode::Char('m') => {
                if let Some(r) = self.target(f) {
                    self.prompt = prompt(Kind::Move, r);
                }
            }
            KeyCode::Char(c @ ('t' | 'T')) => {
                if let Some(r) = self.target(f) {
                    let kind = if c == 't' { Kind::Tag } else { Kind::Untag };
                    self.prompt = prompt(kind, r);
                }
            }
            KeyCode::Char('p') => {
                if let Some(r) = self.target(f) {
                    self.prompt = prompt(Kind::Priority, r);
                }
            }
            KeyCode::Char('e') => {
                if let Some(r) = self.target(f) {
                    self.prompt = Some(Prompt {
                        kind: Kind::Edit,
                        text: r.wire.text.clone(),
                        row: r,
                    });
                }
            }
            KeyCode::Char(c @ ('d' | 'D')) => {
                if let Some(r) = self.target(f) {
                    let kind = if c == 'd' {
                        Kind::Proof
                    } else {
                        Kind::Unverified
                    };
                    self.prompt = prompt(kind, r);
                }
            }
            KeyCode::Char(c @ ('x' | 'X')) => {
                if let Some(r) = self.target(f) {
                    let kind = if c == 'x' { Kind::Why } else { Kind::Dup };
                    self.prompt = prompt(kind, r);
                }
            }
            _ => return Ask::Pass,
        }
        Ask::Done
    }
}

/// Sprint windows as a table (`hub_core::tasks::SprintRow`, the same columns as the web's; LEFT
/// reads `queued`, dim). A window's rows are its page's (`hub_core::sprint_page`), opened from
/// Projects' Sprint tab (projtab.rs), not folded under it.
pub fn sprint_lines(rows: &[tasks::SprintRow], p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let warn_if = |t: &str, bad: bool| {
        cell(
            t.to_string(),
            if bad {
                p.warn()
            } else {
                ratatui::style::Style::new()
            },
        )
    };
    let cells = rows
        .iter()
        .map(|r| {
            let finish = if r.times.late {
                format!("{} late", r.times.finish.full())
            } else {
                r.times.finish.full().to_string()
            };
            vec![
                r.project.clone().into(),
                r.version.clone().into(),
                r.times.started.clone().into(),
                r.times.cut_at.clone().into(),
                match r.times.left.full() {
                    "queued" => cell("queued".to_string(), p.dim()),
                    left => warn_if(left, left == "over"),
                },
                r.done.full().into(),
                warn_if(&finish, r.times.late),
                (if r.build == "none" {
                    "-"
                } else {
                    r.build.as_str()
                })
                .into(),
            ]
        })
        .collect();
    out.extend(
        Table {
            header: tasks::SPRINT_HEADS.iter().map(|(_, h)| *h).collect(),
            rows: cells,
            keep: vec![0, 4, 6, 5, 3, 2, 1, 7],
            right: vec![5],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out
}

fn prio_style(priority: &str, p: Palette) -> ratatui::style::Style {
    match priority {
        "urgent" => p.bad(),
        "high" => p.warn(),
        _ => p.dim(),
    }
}

/// On the tree chip in its own order, the title steps in by the row's depth.
fn row(r: &Row, section: String, view: &View, p: Palette) -> Vec<Cell> {
    let tree = view.chip_order::<Row>().is_some();
    let prio = prio_style(&r.wire.priority, p);
    let tone = if r.wire.state == "doing" || r.in_group() == Some(STARTED) {
        p.good()
    } else {
        Default::default()
    };
    let state = cell(r.state_word().to_string(), tone);
    let mut title = "  ".repeat(if tree { r.depth } else { 0 }) + r.title.text();
    if r.wire.requested {
        title += "  #requested";
    }
    let or_dash = |s: Option<&str>| s.unwrap_or("-").to_string().into();
    let when = r.when();
    vec![
        cell(section, p.head()),
        or_dash(r.wire.r#type.as_deref()),
        or_dash(r.wire.area.as_deref()),
        title.into(),
        or_dash(r.epic.as_deref().or(r.wire.parent.as_deref())),
        cell(r.wire.priority.clone(), prio),
        state,
        or_dash((!when.is_empty()).then_some(when.as_str())),
        or_dash(r.wire.project.as_deref()),
        r.who().to_string().into(),
        or_dash(r.wire.id.as_deref()),
        or_dash(r.wire.version.as_deref()),
        or_dash(r.wire.size.as_deref()),
        r.wire
            .tier
            .map_or("-".to_string(), |t| t.to_string())
            .into(),
        or_dash(r.wire.since.as_deref().map(|d| d.get(5..).unwrap_or(d))),
    ]
}

/// The page, and the line the selected row is on (the app keeps it in view).
pub fn page(f: &Feed, v: &TaskView, p: Palette, w: usize) -> (Vec<Line<'static>>, Option<usize>) {
    let all = scoped(f, v);
    let rows = v.table.view.apply(&all);
    let chips = f.needs.chips(v.table.view.states(&all));
    let mut out = vec![
        clip_line(
            heading(
                if v.project.is_some() {
                    "BOARD"
                } else {
                    "ALL PROJECTS"
                },
                format!(
                    "  {}",
                    tasks::count::words(&v.table.view.state, &chips, rows.len())
                ) + &f
                    .agent_tiers(scope(v))
                    .map_or(String::new(), |t| format!("; {t}")),
                p,
            ),
            w,
        ),
        clip_line(Line::from(v.table.status_over::<Row>(&chips, p)), w),
        status_line(v, p, w),
    ];
    if v.project.is_none() && !f.focus.is_empty() {
        let each: Vec<String> = f
            .focus
            .iter()
            .map(|c| format!("{} {}", c.profile, c.open))
            .collect();
        out.push(clip_line(
            heading(
                "FOCUS",
                format!("  {} open, in the daily note", each.join(", ")),
                p,
            ),
            w,
        ));
    }
    for e in &f.unread() {
        out.push(clip_line(Line::styled(e.to_string(), p.warn()), w));
    }
    out.push(Line::raw(""));
    if rows.is_empty() {
        out.push(Line::styled("No rows match.", p.dim()));
        return (out, None);
    }
    let (mut t, starts) = Table {
        header: HEADER.to_vec(),
        rows: rows
            .iter()
            .zip(tasks::section_labels(
                &rows.iter().map(|r| **r).collect::<Vec<_>>(),
                v.table.view.sorted::<Row>(),
            ))
            .map(|(r, s)| row(r, s, &v.table.view, p))
            .collect(),
        // Indices are HEADER's: the area stays with the title, the type drops first.
        keep: vec![0, 2, 5, 6, 4, 7, 8, 10, 9, 1, 11, 12, 14, 13],
        flex: Some(3),
        flexmin: 20,
        flexkeep: true,
        cap: vec![(2, 16), (4, 24), (7, 18), (11, 16)],
        mark: v.table.mark::<Row>(),
        ..Default::default()
    }
    .fit_wrapped(w, p.head());
    let at = starts.get(v.table.sel).copied().map(|start| {
        let end = starts.get(v.table.sel + 1).copied().unwrap_or(t.len());
        for l in &mut t[start..end] {
            l.style = p.sel();
        }
        out.len() + start
    });
    out.append(&mut t);
    (out, at)
}

/// The selected row in full, for the pane under the rows: what the table clips or leaves out
/// (its id, tags, worker, dates, marker and the sheet line a write lands on).
pub fn preview(r: &Row, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut head = vec![
        r.wire.id.clone().unwrap_or_else(|| "no id".into()),
        group(r),
        r.who().to_string(),
    ];
    head.extend(r.wire.version.iter().cloned());
    head.push(r.wire.state.clone());
    head.push(r.wire.priority.clone());
    head.extend(r.wire.size.iter().map(|s| format!("size/{s}")));
    let mut out: Vec<Line<'static>> = wrap(&head, "  ", w)
        .into_iter()
        .map(|l| clip_line(Line::styled(l, p.head()), w))
        .collect();
    let words: Vec<&str> = r.wire.text.split_whitespace().collect();
    out.extend(
        wrap(&words, " ", w)
            .into_iter()
            .map(|l| clip_line(Line::raw(l), w)),
    );
    // A label, then its items wrapped under one another.
    let field = |k: &str, items: &[String], sep: &str| -> Vec<Line<'static>> {
        wrap(items, sep, w.saturating_sub(7).max(1))
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                let k = if i == 0 { k } else { "" };
                clip_line(
                    Line::from(vec![Span::styled(format!("{k:<7}"), p.dim()), Span::raw(v)]),
                    w,
                )
            })
            .collect()
    };
    if !r.wire.tags.is_empty() || r.wire.requested {
        let mut t: Vec<String> = r.wire.tags.iter().map(|t| format!("#{t}")).collect();
        if r.wire.requested && !r.wire.tags.iter().any(|t| t == "requested") {
            t.push("#requested".into());
        }
        out.extend(field("tags", &t, " "));
    }
    let mut when = vec![];
    if let Some(wk) = &r.worker {
        when.push(format!("worker {wk}"));
    }
    if let Some(d) = &r.wire.since {
        when.push(format!("since {d}"));
    }
    if let Some(d) = &r.wire.filed {
        when.push(format!("filed {d}"));
    }
    if let Some(m) = &r.wire.marker {
        when.push(m.clone());
    }
    if !when.is_empty() {
        out.extend(field("about", &when, "  "));
    }
    if let Some(at) = sheet_line(r) {
        out.extend(field("sheet", &[at], ""));
    }
    out
}

/// The sheet and line a write on `r` lands on; none for a Needs you row, which is on no sheet.
fn sheet_line(r: &Row) -> Option<String> {
    let home = hub_core::plans::home();
    let sheet = match r.wire.sheet.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => r.wire.sheet.clone(),
    };
    r.need.is_none().then(|| format!("{sheet}:{}", r.wire.line))
}

fn status_line(v: &TaskView, p: Palette, w: usize) -> Line<'static> {
    let l = if let Some(pr) = &v.prompt {
        let what = match pr.kind {
            Kind::Add => format!(
                "Add to {} ({}), #urgent, #high, #normal or #low to set it: ",
                group(&pr.row),
                pr.row.who()
            ),
            Kind::Proof => "Done, the proof (pr:N or a URL): ".into(),
            Kind::Unverified => "Done unverified, because: ".into(),
            Kind::Why => "Drop it, because: ".into(),
            Kind::Dup => "Drop it as a duplicate of id: ".into(),
            Kind::Move => "Move to a project, a version vX.Y.Z, or both: ".into(),
            Kind::Edit => "New text (tags stay): ".into(),
            Kind::Tag => "Add tags (size/s, requested; a new size replaces the old): ".into(),
            Kind::Untag => "Remove tags: ".into(),
            Kind::Priority => "Priority (urgent, high, normal or low): ".into(),
        };
        Line::styled(format!("{what}{}_", pr.text), p.warn())
    } else {
        run_said(v.running.as_deref(), v.said.as_ref(), p)
    };
    clip_line(l, w)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fit::plain;
    use agent_core::board_feed;

    /// One open row on a sheet of `profile`, in the section its priority names.
    fn sheet_row(profile: &str, project: Option<&str>, owner: &str, prio: &str, text: &str) -> Row {
        Row {
            wire: board_feed::Row {
                section: Some(
                    match prio {
                        "urgent" => "now",
                        "high" => "next",
                        _ => "backlog",
                    }
                    .to_string(),
                ),
                profile: profile.into(),
                project: project.map(String::from),
                owner: Some(owner.into()),
                version: Some("v0.1.0".into()),
                state: "open".into(),
                priority: prio.into(),
                text: text.into(),
                sheet: format!("/v/{profile}/{}/{owner}.md", project.unwrap_or_default()),
                raw: format!("- [ ] {text}"),
                ..Default::default()
            },
            title: hub_core::display::Shown::title(text),
            ..Default::default()
        }
    }

    pub fn fixture() -> Feed {
        Feed {
            day: "2026-11-04".into(),
            projects: vec![
                tasks::Project {
                    profile: "bnb".into(),
                    project: "demo".into(),
                    agent_open: 1,
                    tiers: Some("Open 1 | Release epics 0 | Epic backlog 0".into()),
                    ..Default::default()
                },
                tasks::Project {
                    profile: "personal".into(),
                    project: "garden".into(),
                    ..Default::default()
                },
            ],
            rows: vec![
                sheet_row("personal", Some("garden"), "human", "low", "water the beds"),
                sheet_row("bnb", Some("demo"), "human", "urgent", "fix the menu"),
                sheet_row("bnb", Some("demo"), "agent", "high", "sweep the logs"),
            ],
            done: vec![{
                let mut r = sheet_row("bnb", Some("demo"), "agent", "high", "ship the title");
                r.wire.state = "done".into();
                r.wire.section = Some("done".into());
                r.wire.closed = Some("2026-11-03".into());
                r.wire.prs = vec!["63".into()];
                r
            }],
            focus: vec![tasks::FocusOpen {
                profile: "bnb".into(),
                open: 1,
            }],
            totals: Some(tasks::Totals {
                open: 3,
                human: 2,
                agent: 1,
                ..Default::default()
            }),
            tiers: Some("Open 1 | Release epics 0 | Epic backlog 0".into()),
            ..Default::default()
        }
    }

    fn text(f: &Feed, v: &TaskView, w: usize) -> String {
        page(f, v, Palette { no_color: true }, w)
            .0
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::from(KeyCode::Char(c))
    }

    fn typed(v: &mut TaskView, f: &Feed, s: &str) {
        for c in s.chars() {
            assert_eq!(v.key(key(c), Some(f), 10), Ask::Done);
        }
    }

    fn enter(v: &mut TaskView, f: &Feed) -> Ask {
        v.key(KeyEvent::from(KeyCode::Enter), Some(f), 10)
    }

    /// Board on its `tree` chip, every owner's open rows: the keys these tests drive are the same on any
    /// chip, and the fixture's rows span both owners.
    fn every_owner() -> TaskView {
        let mut v = TaskView::default();
        v.table.view.state = tasks::TREE.into();
        v
    }

    #[test]
    fn the_rows_are_one_table_in_the_sheets_sections_under_the_focus_count() {
        let f = fixture();
        let mut v = TaskView::default();
        // Board opens on `mine`, the open tasks the human owns; the agents' tasks, the epics, each
        // project's tree and the closed rows are the other chips while no record sorts the groups.
        let s = text(&f, &v, 120);
        assert!(s.contains("mine 2  open 1  epics 0  tree 3  done 1"), "{s}");
        v.table.view.state = tasks::TREE.into();
        let s = text(&f, &v, 120);
        let at = |h: &str| s.find(h).unwrap_or_else(|| panic!("{h} missing from\n{s}"));
        assert!(
            s.contains("ALL PROJECTS  3 rows on tree, 1 on done; Open 1 | Release epics 0"),
            "{s}"
        );
        assert!(
            !s.contains("ship the title"),
            "a closed row is on done alone:\n{s}"
        );
        assert!(at("FOCUS  bnb 1 open, in the daily note") < at("PRIORITY"));
        assert!(
            at("SECTION") < at("TITLE") && at("TITLE") < at("EPIC") && at("PROJECT") < at("OWNER"),
            "{s}"
        );
        assert!(s.contains("demo"), "{s}");
        // The type and area outrank the version, which a wider screen shows.
        assert!(at("TITLE") > at("AREA") && at("AREA") > at("TYPE"), "{s}");
        assert!(text(&f, &v, 160).contains("v0.1.0"));
        // j/k follow the page's order, not the feed's.
        let order: Vec<&str> = shown(&f, &v).iter().map(|r| r.wire.text.as_str()).collect();
        assert_eq!(order, ["fix the menu", "sweep the logs", "water the beds"]);
        let (_, line) = page(&f, &v, Palette { no_color: true }, 120);
        // heading, chips, status, focus count, blank, table header, then the first row.
        assert_eq!(line, Some(6));
        // `done` heads its rows with the day they closed, each with its PR, and they are read-only.
        v.table.view.state = "done".into();
        let s = text(&f, &v, 120);
        assert!(
            s.contains("DONE 11-03 (1)") && s.contains("11-03  pr 63"),
            "{s}"
        );
        assert_eq!(v.key(key('s'), Some(&f), 10), Ask::Done);
        assert!(matches!(&v.said, Some(Err(e)) if e.contains("closed row")));
        let one = TaskView {
            project: Some(("bnb".into(), "demo".into())),
            ..Default::default()
        };
        assert!(
            !text(&f, &one, 120).contains("in the daily note"),
            "one project's rows have no Focus count"
        );
    }

    #[test]
    fn f_steps_past_the_groups_no_record_counts() {
        let f = fixture();
        let mut v = every_owner();
        v.table.view.state = tasks::OPEN_ROWS.into();
        v.key(key('f'), Some(&f), 10);
        assert_eq!(v.table.view.state, "epics", "their chips are not drawn");
    }

    #[test]
    fn the_view_keys_go_through_the_table_and_the_row_keys_stay_the_rows() {
        let f = fixture();
        let mut v = every_owner();
        v.key(key('/'), Some(&f), 10);
        assert!(v.typing());
        typed(&mut v, &f, "GARDEN");
        assert!(text(&f, &v, 120).contains("/GARDEN_"));
        assert_eq!(enter(&mut v, &f), Ask::Done);
        assert_eq!(shown(&f, &v).len(), 1);
        v.key(KeyEvent::from(KeyCode::Esc), Some(&f), 10);
        assert_eq!(
            shown(&f, &v).len(),
            2,
            "Esc clears the view, back to Board's first chip, mine"
        );
        v.table.view.state = tasks::TREE.into();

        v.key(key('/'), Some(&f), 10);
        typed(&mut v, &f, "owner:agent");
        enter(&mut v, &f);
        assert_eq!(shown(&f, &v)[0].wire.text, "sweep the logs");
        assert!(
            text(&f, &v, 120).contains("1 row on tree, 1 on done;"),
            "the open agent row, and the closed one on its own chip"
        );
        v.key(KeyEvent::from(KeyCode::Esc), Some(&f), 10);

        // f steps the chips, c the sort column, S its direction; s is still Start.
        v.key(key('f'), Some(&f), 10);
        assert_eq!(v.table.view.state, "open", "f steps from mine to open");
        v.key(KeyEvent::from(KeyCode::Esc), Some(&f), 10);
        v.key(key('c'), Some(&f), 10);
        assert_eq!(v.table.view.sort, "section");
        for _ in 0..=HEADER.len() {
            v.key(key('c'), Some(&f), 10);
            assert!(!["profile", "tag"].contains(&v.table.view.sort.as_str()));
        }
        assert_eq!(v.table.view.sort, "section", "c comes back round");
        v.key(key('c'), Some(&f), 10);
        assert_eq!(v.table.view.sort, "type");
        v.key(key('c'), Some(&f), 10);
        assert_eq!(v.table.view.sort, "area");
        v.key(key('c'), Some(&f), 10);
        assert_eq!(v.table.view.sort, "title");
        v.key(key('c'), Some(&f), 10);
        v.key(key('c'), Some(&f), 10);
        assert_eq!(v.table.view.sort, "priority");
        assert!(text(&f, &v, 120).contains("PRIORITY v"));
        v.key(key('S'), Some(&f), 10);
        assert_eq!(shown(&f, &v)[0].wire.text, "water the beds");
        assert!(matches!(v.key(key('s'), Some(&f), 10), Ask::Write(..)));
        v.key(KeyEvent::from(KeyCode::Esc), Some(&f), 10);
        assert_eq!(
            v.key(key('l'), Some(&f), 10),
            Ask::Pass,
            "the owner filter is /owner:"
        );

        v.table.view.q = "nothing like it".into();
        assert!(text(&f, &v, 120).contains("No rows match."));
    }

    #[test]
    fn a_write_after_a_search_lands_on_the_row_on_screen() {
        let f = fixture();
        let mut v = every_owner();
        v.table.view.q = "garden".into();
        let Ask::Write(label, w) = v.key(key('s'), Some(&f), 10) else {
            panic!("start runs")
        };
        assert_eq!(label, "start in personal/garden");
        assert_eq!(tasks::argv(&w).unwrap()[7], "- [ ] water the beds");
    }

    #[test]
    fn a_home_read_whole_with_nothing_waiting_shows_human_0() {
        let (mut f, v) = (fixture(), every_owner());
        assert!(!text(&f, &v, 200).contains("human 0"), "Home not read");
        f.needs.whole = true;
        assert!(
            text(&f, &v, 200).contains("human 0"),
            "{}",
            text(&f, &v, 200)
        );
    }

    #[test]
    fn a_needs_you_row_takes_no_write_and_opens_no_sheet() {
        let mut f = fixture();
        f.needs.rows = vec![Row {
            need: Some(tasks::needs::Waits {
                key: "ask:a1".into(),
                words: hub_core::display::Shown::note("Question"),
                link: hub_core::links::Link::to(hub_core::links::Kind::Ask, "a1"),
            }),
            ..sheet_row("personal", Some("garden"), "human", "high", "which hose")
        }];
        let mut v = TaskView::default();
        v.table.view.state = tasks::needs::ON_YOU.into();
        for c in ['s', 'o'] {
            v.said = None;
            assert_eq!(v.key(key(c), Some(&f), 10), Ask::Done, "{c}");
            assert!(
                matches!(&v.said, Some(Err(e)) if e == NEED),
                "{c}: {:?}",
                v.said
            );
        }
    }

    #[test]
    fn writes_carry_the_rows_raw_line() {
        let f = fixture();
        let mut v = every_owner();
        let Ask::Write(label, w) = v.key(key('s'), Some(&f), 10) else {
            panic!("start runs")
        };
        assert_eq!(label, "start in bnb/demo");
        assert_eq!(
            tasks::argv(&w).unwrap(),
            [
                "fleet-dispatch",
                "promote",
                "--project",
                "demo",
                "--profile",
                "bnb",
                "--raw",
                "- [ ] fix the menu"
            ]
        );

        // A drop says why, or names the row it duplicates; Esc drops nothing.
        v.key(key('x'), Some(&f), 10);
        assert!(text(&f, &v, 160).contains("Drop it, because: "));
        assert_eq!(
            enter(&mut v, &f),
            Ask::Done,
            "a drop with no reason is refused"
        );
        assert!(
            matches!(&v.said, Some(Err(e)) if e.contains("why")),
            "{:?}",
            v.said
        );
        v.key(key('x'), Some(&f), 10);
        assert_eq!(v.key(KeyEvent::from(KeyCode::Esc), Some(&f), 10), Ask::Done);
        assert!(v.prompt.is_none());
        v.key(key('X'), Some(&f), 10);
        typed(&mut v, &f, "ar-142");
        let Ask::Write(label, w) = enter(&mut v, &f) else {
            panic!("a drop runs")
        };
        assert_eq!(label, "drop in bnb/demo");
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            [
                "--exact",
                "drop",
                "--dup=ar-142",
                "--",
                "- [ ] fix the menu"
            ]
        );

        v.key(key('d'), Some(&f), 10);
        assert_eq!(
            enter(&mut v, &f),
            Ask::Done,
            "a done with no proof is refused"
        );
        assert!(
            matches!(&v.said, Some(Err(e)) if e.contains("proof")),
            "{:?}",
            v.said
        );
        v.key(key('D'), Some(&f), 10);
        typed(&mut v, &f, "checked by hand");
        let Ask::Write(_, w) = enter(&mut v, &f) else {
            panic!("done runs")
        };
        assert_eq!(
            w.verb,
            Verb::Done {
                raw: "- [ ] fix the menu".into(),
                proof: None,
                unverified: Some("checked by hand".into())
            }
        );
    }

    #[test]
    fn move_edit_and_the_version_keys_carry_the_rows_raw_line() {
        let f = fixture();
        let mut v = every_owner();
        assert_eq!(v.selected(&f).unwrap().wire.text, "fix the menu");

        v.key(key('m'), Some(&f), 10);
        typed(&mut v, &f, "garden v0.2.0");
        let Ask::Write(label, w) = enter(&mut v, &f) else {
            panic!("move runs")
        };
        assert_eq!(label, "move in bnb/demo");
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            [
                "--exact",
                "move",
                "--project",
                "garden",
                "--to",
                "v0.2.0",
                "--",
                "- [ ] fix the menu"
            ]
        );
        v.key(key('m'), Some(&f), 10);
        assert_eq!(enter(&mut v, &f), Ask::Done, "a move to nowhere is refused");
        assert!(matches!(&v.said, Some(Err(e)) if e.contains("move to")));

        v.key(key('e'), Some(&f), 10);
        assert_eq!(
            v.prompt.as_ref().unwrap().text,
            "fix the menu",
            "edit starts from the text"
        );
        typed(&mut v, &f, " bar");
        let Ask::Write(_, w) = enter(&mut v, &f) else {
            panic!("edit runs")
        };
        assert_eq!(
            w.verb,
            Verb::new_text("- [ ] fix the menu", "fix the menu bar")
        );

        v.key(key('p'), Some(&f), 10);
        assert_eq!(v.prompt.as_ref().unwrap().text, "", "priority starts empty");
        typed(&mut v, &f, "high");
        let Ask::Write(label, w) = enter(&mut v, &f) else {
            panic!("priority runs")
        };
        assert_eq!(label, "priority in bnb/demo");
        assert_eq!(
            w.verb,
            Verb::Tag {
                raw: "- [ ] fix the menu".into(),
                add: vec!["high".into()],
                remove: vec![]
            }
        );
        v.key(key('p'), Some(&f), 10);
        typed(&mut v, &f, "medium");
        assert_eq!(enter(&mut v, &f), Ask::Done, "a retired word is refused");
        assert!(matches!(&v.said, Some(Err(e)) if e.contains("priority is")));

        let Ask::Write(label, w) = v.key(key('+'), Some(&f), 10) else {
            panic!("+ runs")
        };
        assert_eq!(label, "a release sooner in bnb/demo");
        assert_eq!(
            w.verb,
            Verb::Promote {
                raw: "- [ ] fix the menu".into()
            }
        );
        let Ask::Write(_, w) = v.key(key('-'), Some(&f), 10) else {
            panic!("- runs")
        };
        assert_eq!(
            w.verb,
            Verb::Demote {
                raw: "- [ ] fix the menu".into()
            }
        );

        assert_eq!(
            v.key(key('o'), Some(&f), 10),
            Ask::Open("/v/bnb/demo/human.md".into(), 0)
        );
    }

    #[test]
    fn add_goes_to_the_selected_rows_project_and_owner() {
        let f = fixture();
        let mut v = every_owner();
        v.key(key('j'), Some(&f), 10);
        let sel = v.selected(&f).unwrap().clone();
        v.key(key('a'), Some(&f), 10);
        // Every letter types while the prompt is open, q and the tab digits too.
        typed(&mut v, &f, "q1 menu sticks #urgent");
        let Ask::Write(label, w) = enter(&mut v, &f) else {
            panic!("add runs")
        };
        assert_eq!(label, format!("add to {} ({})", group(&sel), sel.who()));
        let a = tasks::argv(&w).unwrap();
        assert!(
            a.ends_with(&["--".into(), "q1 menu sticks #urgent".into()]),
            "{a:?}"
        );
        assert!(a.contains(&"add".to_string()));

        v.running = Some("add".into());
        v.key(key('a'), Some(&f), 10);
        assert!(v.prompt.is_none(), "no second write while one runs");
        assert_eq!(v.key(key('z'), Some(&f), 10), Ask::Pass);
    }

    #[test]
    fn a_new_read_keeps_the_selection_on_its_line() {
        let f = fixture();
        let mut v = every_owner();
        v.table.sel = 1;
        let was = v.selected(&f).cloned();
        let mut fewer = fixture();
        fewer.rows.remove(1);
        v.reselect(was, &fewer);
        assert_eq!(v.selected(&fewer).unwrap().wire.text, "sweep the logs");
        v.reselect(None, &Feed::default());
        assert_eq!(v.table.sel, 0);
    }

    #[test]
    fn one_project_wraps_its_rows_whole_and_t_tags_the_selected_one() {
        let mut f = fixture();
        f.rows[1].wire.text = "fix the menu so the back button maps".into();
        f.rows[1].title = hub_core::display::Shown::title(&f.rows[1].wire.text);
        f.rows[1].wire.size = Some("m".into());
        let mut v = TaskView {
            project: Some(("bnb".into(), "demo".into())),
            ..Default::default()
        };
        assert_eq!(
            shown(&f, &v).len(),
            1,
            "a project opens on mine: its human sheet's rows"
        );
        v.table.view.state = tasks::TREE.into();
        assert_eq!(shown(&f, &v).len(), 2, "only bnb/demo's rows");
        let s = text(&f, &v, 60);
        assert!(
            s.contains("BOARD  2 rows on tree, 1 on done; Open 1 | Release epics 0"),
            "{s}"
        );
        let mut windowed = f.clone();
        windowed.sprints = vec![tasks::SprintLine {
            profile: "bnb".into(),
            project: "demo".into(),
            version: "v0.3.0".into(),
            cut: Some("2026-01-01T14:00".into()),
            ..Default::default()
        }];
        let s = text(&windowed, &v, 100);
        assert!(
            !s.contains("SPRINTS") && !s.contains("v0.3.0"),
            "Board shows rows only; the windows are Projects' Sprints tab's:\n{s}"
        );
        // The chip line (mine .. done) clips under 66 columns; the table under it never does.
        let s = text(&f, &v, 60);
        let table = &s[s.find("SECTION").unwrap()..];
        assert!(!table.contains('~'), "no row is clipped:\n{s}");
        assert!(
            s.contains("the menu") && s.contains("maps"),
            "the title wraps whole:\n{s}"
        );
        // The selected row is lit on every line it wraps onto.
        let (lines, at) = page(&f, &v, Palette::default(), 50);
        let at = at.unwrap();
        assert_eq!(lines[at].style, lines[at + 1].style);
        assert!(
            plain(&lines[at + 1]).starts_with(' '),
            "{:?}",
            plain(&lines[at + 1])
        );

        v.key(key('t'), Some(&f), 10);
        assert!(text(&f, &v, 160).contains("Add tags"));
        typed(&mut v, &f, "size/s #requested");
        let Ask::Write(label, w) = enter(&mut v, &f) else {
            panic!("tag runs")
        };
        assert_eq!(label, "tag in bnb/demo");
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            [
                "--exact",
                "tag",
                "--add=size/s",
                "--add=requested",
                "--",
                "- [ ] fix the menu"
            ]
        );
        v.key(key('T'), Some(&f), 10);
        typed(&mut v, &f, "v0.2.0");
        assert_eq!(enter(&mut v, &f), Ask::Done, "a release is move's");
        assert!(matches!(&v.said, Some(Err(e)) if e.contains("release")));
    }

    #[test]
    fn the_preview_shows_the_selected_row_whole_with_what_the_table_leaves_out() {
        let mut f = fixture();
        let r = &mut f.rows[1];
        r.wire.id = Some("bnb-7".into());
        r.wire.size = Some("m".into());
        r.wire.tags = vec!["p1".into(), "size/m".into()];
        r.wire.since = Some("2026-10-27".into());
        r.wire.marker = Some("carried:3 id:bnb-7".into());
        r.wire.line = 36;
        r.wire.text = "fix the menu so the back button returns to the map".into();
        let l: Vec<String> = preview(&f.rows[1], Palette { no_color: true }, 30)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(
            l,
            [
                "bnb-7  bnb/demo  human  v0.1.0",
                "open  urgent  size/m",
                "fix the menu so the back",
                "button returns to the map",
                "tags   #p1 #size/m",
                "about  since 2026-10-27",
                "       carried:3 id:bnb-7",
                "sheet  /v/bnb/demo/human.md:36",
            ],
            "nothing is clipped: every part wraps between words"
        );

        // A row with nothing extra: no tags or about line, and it says it has no id.
        let l: Vec<String> = preview(&f.rows[0], Palette { no_color: true }, 80)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(
            l,
            [
                "no id  personal/garden  human  v0.1.0  open  low",
                "water the beds",
                "sheet  /v/personal/garden/human.md:0"
            ]
        );
    }
}
