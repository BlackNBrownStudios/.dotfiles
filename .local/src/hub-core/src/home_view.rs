//! Home described once: Needs you, the day's decisions, Since last night and Proposals, as the
//! sections hub-tui `pagedraw.rs` and agent-web `page.js` both draw. The joins are `home`,
//! `briefing` and `proposals`; this file only words them. Each row that opens a record carries
//! its key, and each button is a control (`Ctl`) the web wires and the terminal keys.

use std::collections::BTreeMap;

use agent_core::fmt::dur_since;

use crate::briefing::{self, Fix, Night};
use crate::display::Shown;
use crate::home::{Home, Need};
use crate::proposals::{Proposal, StreamRow};
use crate::table::Summary;
use crate::view::{Cell, Col, Ctl, Head, Kind, Part, Row, Run, Section, Table, Tone};

/// Queue a fix per area name, as the terminal holds it: None while it runs, then what the queue
/// answered. The web holds its own and sends none.
pub type Fixes = BTreeMap<String, Option<Result<String, String>>>;

/// The row a fix is queued for next: the first bad area with no fix in the queue, or whose
/// queueing failed here.
pub fn next_fix<'a>(n: &'a Night, fixes: &Fixes) -> Option<(&'static str, &'a Fix)> {
    n.rows.iter().find_map(|r| {
        let f = r.fix.as_ref()?;
        let open = match fixes.get(r.area.name) {
            None => f.queue_item.is_none(),
            Some(local) => matches!(local, Some(Err(_))),
        };
        open.then_some((r.area.name, f))
    })
}

/// What could not be read, first, so a short list never reads as an all-clear.
pub fn errors(errs: &[Shown]) -> Section {
    Section {
        id: "errors",
        head: None,
        parts: errs
            .iter()
            .filter(|e| !e.is_empty())
            .map(|e| Part::Tiles {
                tiles: vec![crate::view::Tile::figure(
                    "Read",
                    crate::reading::NOT_READ,
                    Tone::Warn,
                )
                .noted(e.full())],
            })
            .collect(),
    }
}

/// Needs you's columns (`Need`'s `COLUMNS`): the rank's two factors, WAITED and HOLDS, outlast
/// PROJECT as the page narrows, and WHAT takes the room left. With no sort asked for (`ranked`)
/// the rank is the order, and its header says so: `rank ^`.
fn need_cols(ranked: bool) -> Vec<Col> {
    vec![
        Col::new("rank", if ranked { "rank ^" } else { "rank" }, true, 4),
        Col::new("kind", "kind", false, 0),
        Col::new("project", "project", false, 3).capped(22),
        Col::new("waited", "waited", true, 1),
        Col::new("holds", "holds", false, 2).capped(20).clamp(),
        Col::new("what", "what", false, 0).lead().flex(40),
    ]
}

/// A need as a row keyed by `Need::key`. A row the judge left to a machine is dim and marked
/// `~` (it ranks below every row only the human can act on); a condition, which no wait
/// counted, is red.
fn need_row(n: &Need, now: i64) -> Row {
    let machine = n.score.as_ref().is_some_and(|s| !s.human);
    let (mark, tone) = match &n.score {
        None => ("", Tone::Bad),
        Some(_) if machine => ("~", Tone::Dim),
        Some(_) => ("", Tone::Plain),
    };
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    Row {
        key: Some(n.key()),
        ..Row::of(vec![
            Cell::new(&n.rank.to_string()),
            Cell::tone(&format!("{mark}{}", n.need.label()), tone),
            Cell::new(&dash(&n.project)),
            Cell::new(&dur_since(n.since, now)),
            Cell::tone(&dash(&n.holds()), Tone::Dim),
            Cell::tone(n.text.full(), if machine { Tone::Dim } else { Tone::Plain }),
        ])
    }
}

/// Needs you: the rows `view` keeps, in rank unless a sort is asked for, and `left` rows past
/// them that a surface with no pager says it left out.
pub fn needs(rows: &[&Need], view: Summary, left: usize, now: i64) -> Section {
    let empty = if view.total == 0 {
        "Nothing waits on you."
    } else {
        "No needs match."
    };
    let ranked = view.sort.is_empty();
    // The head rides on the table, so its chips and typed query draw under it.
    Section {
        id: "needs",
        head: None,
        parts: vec![Part::table(Table {
            pre: "n",
            id: "home-need",
            hint: "search, or kind:ask project:dotfiles -kind:red",
            head: Some(Head {
                count: (view.total > 0).then(|| view.count()),
                ..Head::new("Needs you", Tone::Plain, None)
            }),
            view: Some(view),
            cols: need_cols(ranked),
            rows: rows.iter().map(|n| need_row(n, now)).collect(),
            empty: Some(Shown::note(empty)),
            more: (left > 0).then(|| Shown::note_kept(&format!("+{left} more"))),
        })],
    }
}

/// The day's decisions (`Home::decisions`) under Needs you's columns, in rank order with no
/// view: they wait on you, but not now. None with none.
pub fn decide(rows: &[Need], now: i64) -> Option<Section> {
    (!rows.is_empty()).then(|| Section {
        id: "decide",
        head: Some(Head {
            count: Some(rows.len().to_string()),
            ..Head::new("Decide", Tone::Plain, None)
        }),
        parts: vec![Part::table(Table {
            id: "home-decide",
            cols: need_cols(false),
            rows: rows.iter().map(|n| need_row(n, now)).collect(),
            ..Table::default()
        })],
    })
}

/// An area's fix: what the queue holds, or the Queue a fix control (the web draws it alone),
/// worded with what the terminal's own queueing answered (`fixes`) and the next one `F` takes.
fn fix_cell(name: &str, fix: Option<&Fix>, fixes: &Fixes, next: bool) -> Cell {
    let Some(f) = fix else {
        return Cell::default();
    };
    let (v, tone) = match (&f.queue_item, fixes.get(name)) {
        (_, Some(None)) => ("queueing".to_string(), Tone::Dim),
        (_, Some(Some(Ok(slug)))) => (format!("queued {slug}"), Tone::Dim),
        (_, Some(Some(Err(e)))) if next => (format!("F retry: {e}"), Tone::Warn),
        (_, Some(Some(Err(e)))) => (format!("failed: {e}"), Tone::Warn),
        (Some(slug), None) => return Cell::tone(&format!("queued {slug}"), Tone::Dim),
        (None, None) if next => ("F queue a fix".to_string(), Tone::Plain),
        (None, None) => ("queue a fix".to_string(), Tone::Dim),
    };
    Cell {
        ctl: Some(Ctl {
            sole: true,
            ..Ctl::new("fix", name)
        }),
        ..Cell::tone(&v, tone)
    }
}

/// An area's row: its name linking to its tab, its level, its line, its fix (`next`: the one `F`
/// takes) and its details.
fn night_row(r: &briefing::NightRow, fixes: &Fixes, next: bool) -> Row {
    let a = &r.area;
    let level = match a.level {
        briefing::Level::Bad => Tone::Bad,
        _ => Tone::Warn,
    };
    let details: Vec<&str> = a.details.iter().map(Shown::full).collect();
    Row::of(vec![
        Cell {
            href: Some(a.link.to_string()),
            ..Cell::new(a.name)
        },
        Cell::tone(a.level.word(), level),
        Cell::new(a.line.full()),
        fix_cell(a.name, r.fix.as_ref(), fixes, next),
        Cell::new(&details.join("; ")),
    ])
}

/// Since last night: the areas that are not ok, each linking to the tab that owns its fact, a
/// bad one with its fix; the ok ones in one dim line (dashboards rule 4). None is not read yet,
/// which says so and is never an all-clear.
pub fn night(n: Option<&Night>, fixes: &Fixes) -> Section {
    let head = |tone, says: &str| Some(Head::new("Since last night", tone, Some(says)));
    let Some(n) = n else {
        return Section {
            id: "night",
            head: head(Tone::Plain, "reading"),
            parts: vec![],
        };
    };
    let bad = n.rows.iter().any(|r| r.area.level == briefing::Level::Bad);
    let tone = match bad {
        true => Tone::Bad,
        false => Tone::warn_if(!n.errors.is_empty() || !n.rows.is_empty(), Tone::Plain),
    };
    let mut parts = errors(&n.errors).parts;
    let next = next_fix(n, fixes).map(|(name, _)| name);
    if !n.rows.is_empty() {
        let rows = n
            .rows
            .iter()
            .map(|r| night_row(r, fixes, next == Some(r.area.name)));
        parts.push(Part::table(Table {
            id: "home-night",
            cols: vec![
                Col::new("area", "area", false, 0).lead(),
                Col::new("state", "level", false, 1).pill(),
                Col::new("what", "what", false, 0).flex(20),
                Col::new("fix", "fix", false, 2).capped(34),
                Col::new("details", "details", false, 3).capped(40).clamp(),
            ],
            rows: rows.collect(),
            ..Table::default()
        }));
    }
    if !n.ok_line.is_empty() {
        parts.push(Part::line(n.ok_line.full(), Tone::Plain));
    }
    Section {
        id: "night",
        head: head(tone, &format!("since {}", n.since_label.text())),
        parts,
    }
}

/// The stream the records table is searched to (`stream:=<name>`), which a stream row's click sets.
fn open_stream(v: Option<&Summary>) -> &str {
    v.and_then(|v| v.q.strip_prefix("stream:="))
        .filter(|s| !s.contains(char::is_whitespace))
        .unwrap_or("")
}

/// A proposal as a row keyed by its id: the action column is its Accept and Reject (the web's).
fn proposal_row(p: &Proposal, now: i64) -> Row {
    let failed = p.error.as_ref().is_some_and(|e| !e.full().is_empty());
    let ago = p.at().map(|t| dur_since(Some(t), now));
    Row {
        key: Some(p.id.clone()),
        ..Row::of(vec![
            Cell::new(&p.stream),
            Cell::new(&p.project),
            Cell {
                more: failed
                    .then(|| Run::new("accept failed", Tone::Warn))
                    .into_iter()
                    .collect(),
                ..Cell::new(p.title.full())
            },
            Cell {
                tip: Some(Shown::note_kept(&p.created)),
                ..Cell::new(ago.as_deref().unwrap_or("-"))
            },
            Cell {
                ctl: Some(Ctl {
                    sole: true,
                    ..Ctl::new("prop", &p.id)
                }),
                ..Cell::new(&p.verb)
            },
        ])
    }
}

/// The streams table: one row per stream (`proposals::by_stream`), the `open` one marked.
fn streams_table(streams: &[StreamRow], view: Option<Summary>, open: &str, now: i64) -> Table {
    let ago = |t: Option<i64>| t.map_or("-".to_string(), |t| dur_since(Some(t), now));
    let rows = streams.iter().map(|r| Row {
        key: Some(r.stream.clone()),
        kind: if r.stream == open {
            Kind::Sel
        } else {
            Kind::Plain
        },
        ..Row::of(vec![
            Cell::new(&r.stream),
            Cell::new(&r.project),
            Cell::new(&ago(r.newest)),
            Cell::new(&ago(r.oldest)),
            Cell::new(&r.count.to_string()),
        ])
    });
    Table {
        pre: "t",
        id: "home-str",
        hint: "search, or project:dotfiles",
        view,
        cols: vec![
            Col::new("stream", "stream", false, 0).lead().flex(12),
            Col::new("project", "project", false, 2).capped(24),
            Col::new("newest", "newest", true, 4),
            Col::new("oldest", "oldest", true, 3),
            Col::new("count", "count", true, 1).named(),
        ],
        rows: rows.collect(),
        empty: Some(Shown::note("No stream matches.")),
        ..Table::default()
    }
}

/// The records a proposals search keeps, each with its Accept and Reject.
fn records_table(kept: &[&Proposal], view: Summary, now: i64) -> Table {
    Table {
        id: "home-prop",
        hint: "search, or stream:dream project:dotfiles",
        view: Some(view),
        cols: vec![
            Col::new("stream", "stream", false, 3),
            Col::new("project", "project", false, 2),
            Col::new("proposal", "proposal", false, 0).flex(20),
            Col::new("created", "age", true, 1),
            Col::new("verb", "action", false, 0),
        ],
        rows: kept.iter().map(|p| proposal_row(p, now)).collect(),
        empty: Some(Shown::note("No proposal matches.")),
        ..Table::default()
    }
}

/// What the Proposals head says when there is no proposal and no stream.
fn no_proposals(h: &Home) -> String {
    match (h.proposals_failed, h.proposals_unread) {
        (true, _) => crate::reading::State::NotRead("proposals, see above".into()).words(""),
        (false, true) => "reading".into(),
        (false, false) => "Nothing proposed.".into(),
    }
}

/// Proposals: the streams table under `streams_view` where the surface searches them, the
/// picked stream marked; and, when a search is in force, the records it keeps (`records`).
pub fn proposals(
    h: &Home,
    streams: &[StreamRow],
    streams_view: Option<Summary>,
    records: Option<(&[&Proposal], Summary)>,
    now: i64,
) -> Section {
    let head = Head {
        count: (!h.proposals_head.is_empty()).then(|| h.proposals_head.text().to_string()),
        ..Head::new(
            "Proposals",
            Tone::warn_if(h.proposals_failed, Tone::Plain),
            None,
        )
    };
    if h.proposals.is_empty() && streams.is_empty() {
        return Section {
            id: "proposals",
            head: Some(Head {
                says: Some(Shown::note_kept(&no_proposals(h))),
                ..head
            }),
            parts: vec![],
        };
    }
    let open = open_stream(records.as_ref().map(|(_, v)| v)).to_string();
    let mut parts = vec![Part::table(streams_table(
        streams,
        streams_view,
        &open,
        now,
    ))];
    if let Some((kept, view)) = records {
        parts.push(Part::table(records_table(kept, view, now)));
    }
    Section {
        id: "proposals",
        head: Some(head),
        parts,
    }
}

#[cfg(test)]
mod tests;
