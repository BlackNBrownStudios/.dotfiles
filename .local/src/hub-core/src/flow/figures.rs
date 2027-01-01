//! The picked rail entry's figures, described once for both hubs: the snapshot's age, why it
//! stopped, its path and owner, its facts, the loops and exits that leave it, and its problems
//! (`view::Part`s). The hub TUI draws them under the open entry (`flowline.rs`), agent-web on
//! Stats (`flow.js`), each by its one page drawer; neither words a figure of its own.

use super::{Link, LinkState, Node, Pick, Rail, Toggle, Trouble};
use crate::display::Shown;
use crate::links::{Kind as To, Link as At};
use crate::view::{Cell, Col, Fold, Kind, Part, Row, Run, Table, Tile, Tone};

/// Problems listed under the open entry; the head counts them all, and more would push the table
/// off a laptop screen.
// mechanism: a display cut so the table fits a laptop screen, no operator choice
pub const SHOWN_PROBLEMS: usize = 4;

pub fn problems<'a>(e: &Pick<'a>) -> &'a [Trouble] {
    match e {
        Pick::Node(n) => &n.problems,
        Pick::Link(l) => &l.problems,
    }
}

/// How old the snapshot's figures are, a tile in red when stale; nothing for a rail that has none.
fn snapshot(r: &Rail) -> Option<Part> {
    if r.reading || r.absent || r.error.is_some() {
        return None;
    }
    let tile = |value: &str, tone: Tone, sub: Vec<Run>| Part::Tiles {
        tiles: vec![Tile {
            label: Shown::name("Snapshot age"),
            value: Shown::name(value),
            hue: "c-other",
            tone,
            sub,
            ..Tile::default()
        }],
    };
    let Some(age) = &r.age else {
        return r.stale.then(|| {
            tile(
                crate::reading::NO_DATA,
                Tone::Bad,
                vec![Run::new("stale", Tone::Dim)],
            )
        });
    };
    let said = match (&r.as_of, r.stale) {
        (Some(a), true) => format!("stale, as of {a}"),
        (Some(a), false) => format!("as of {a}"),
        (None, true) => "stale".to_string(),
        (None, false) => String::new(),
    };
    let at = (!said.is_empty())
        .then(|| Run::new(&said, Tone::Dim))
        .into_iter()
        .collect();
    let tone = if r.stale { Tone::Bad } else { Tone::Plain };
    Some(tile(age.full(), tone, at))
}

/// Why it stopped, whole: `Stopped: ...` or `Held: ...` for a state, the hold's own sentence for a
/// held link and `Paused: ...` for a paused one.
fn stop(e: &Pick) -> Vec<Part> {
    match e {
        Pick::Link(l) => link_stop(l),
        Pick::Node(n) => n
            .stop
            .iter()
            .map(|s| {
                let lead = if n.calm { "Held" } else { "Stopped" };
                Part::Tiles {
                    tiles: vec![Tile::figure("State", lead, e.tone()).noted(s.full())],
                }
            })
            .collect(),
    }
}

fn link_stop(l: &Link) -> Vec<Part> {
    let Some(s) = &l.stop else { return vec![] };
    let said = if l.state == LinkState::Held {
        crate::vitals::title(s.full())
    } else {
        format!("Paused: {}", s.full())
    };
    let mut out = vec![Part::Tiles {
        tiles: vec![Tile::figure(
            "Transition",
            if l.state == LinkState::Held {
                "Held"
            } else {
                "Paused"
            },
            Pick::Link(l).tone(),
        )
        .noted(&said)],
    }];
    if l.switch == Toggle::Locked {
        out.push(Part::line(
            "A session's claim: its holder releases it.",
            Tone::Plain,
        ));
    }
    out
}

/// The terminal key a link's switch answers to, as a hint; the web's is the button on the rail.
fn switch_keys(l: &Link) -> Option<Part> {
    match l.switch {
        Toggle::Hold => Some("H holds it"),
        Toggle::Release => Some("H releases it"),
        Toggle::Locked | Toggle::None => None,
    }
    .map(|keys| Part::Keys { keys })
}

fn cols_moves() -> Vec<Col> {
    vec![
        Col::new("move", "leaves by", false, 0),
        Col::new("n", "24h", true, 1),
        Col::new("path", "path", false, 2),
        Col::new("switch", "switch", false, 3),
    ]
}

/// The loops and exits that leave a state, one row each: its words, 24h count (`-` unread), path,
/// and the stage switch that governs it.
fn moves(n: &Node) -> Option<Part> {
    if n.moves.is_empty() {
        return None;
    }
    let rows = n
        .moves
        .iter()
        .map(|m| {
            let held = if m.held { " (held)" } else { "" };
            Row::plain([
                format!("{} {}", m.kind, m.label.full()),
                m.count.map_or("-".into(), |c| c.to_string()),
                m.path.clone(),
                m.switch
                    .as_ref()
                    .map_or(String::new(), |s| format!("{s}{held}")),
            ])
        })
        .collect();
    Some(Part::table(Table {
        id: "flow-moves",
        cols: cols_moves(),
        rows,
        ..Table::default()
    }))
}

fn cols_problems() -> Vec<Col> {
    vec![
        Col::new("time", "time", false, 0),
        Col::new("what", "what happened", false, 1).capped(24),
        Col::new("subject", "about", false, 2).capped(10),
    ]
}

/// One problem as a row: its time, what happened and why (the whole sentence on hover), and what
/// it was about, linked to its queue item when it has one. The marked row is the cursor's.
fn problem(t: &Trouble, marked: bool) -> Row {
    let n = if t.n > 1 {
        format!(" {}x", t.n)
    } else {
        String::new()
    };
    let what = Cell {
        tip: Some(t.text.clone()),
        ..Cell::new(&format!("{}{n} {}", t.kind, t.why.full()))
    };
    let about = Cell {
        href: t
            .queue_item
            .as_ref()
            .map(|i| At::to(To::Queue, i.clone()).href()),
        ..Cell::new(t.subject.full())
    };
    let row = Row::of(vec![Cell::new(&t.at), what, about]);
    if marked {
        row.kind(Kind::Sel)
    } else {
        row
    }
}

/// The count and the newest few, in a fold the reader may shut: `marked` is the row the terminal's
/// cursor is on.
fn problem_fold(e: &Pick, marked: Option<usize>) -> Option<Part> {
    let all = problems(e);
    let n = match e {
        Pick::Node(n) => n.problems_n,
        Pick::Link(l) => l.problems_n,
    };
    if n == 0 {
        return None;
    }
    let shown = &all[..all.len().min(SHOWN_PROBLEMS)];
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, t)| problem(t, marked == Some(i)))
        .collect();
    let mut parts = vec![Part::table(Table {
        id: "flow-problems",
        cols: cols_problems(),
        rows,
        ..Table::default()
    })];
    if n > shown.len() {
        parts.push(Part::line(
            &format!("and {} more", n - shown.len()),
            Tone::Plain,
        ));
    }
    Some(Part::Fold {
        fold: Fold::web("rprob"),
        name: Shown::note_kept(&format!("Problems, 24h {n}")),
        parts,
    })
}

/// The facts as name and value lines, a link's path, owner and what passes while it is held first.
fn facts(e: &Pick) -> Vec<Part> {
    let own: Vec<(&str, String)> = match e {
        Pick::Link(l) => [
            Some(("Path", l.path.clone())),
            Some(("Owner", l.owner.clone())),
            l.passes
                .as_ref()
                .map(|p| ("While held, gets through", p.full().to_string())),
        ]
        .into_iter()
        .flatten()
        .collect(),
        Pick::Node(_) => vec![],
    };
    let listed = match e {
        Pick::Node(n) => &n.facts,
        Pick::Link(l) => &l.facts,
    };
    own.iter()
        .map(|(k, v)| Part::line(&format!("{}: {}", k, v), Tone::Plain))
        .chain(listed.iter().map(|f| {
            Part::line(
                &format!("{}: {}", f.label.full(), f.value.full()),
                Tone::Plain,
            )
        }))
        .collect()
}

/// The entry's sublines that name no page of their own: one line each.
fn subs(n: &Node) -> Vec<Part> {
    n.subs
        .iter()
        .filter(|s| s.to.is_none() && s.href.is_none())
        .map(|s| {
            if s.hot {
                Part::Tiles {
                    tiles: vec![
                        Tile::figure("State", "Needs action", Tone::Warn).noted(s.text.full())
                    ],
                }
            } else {
                Part::line(s.text.full(), Tone::Plain)
            }
        })
        .collect()
}

/// What the web puts over the figures, the card's head: the snapshot's age, the entry with its
/// count and state, and a state's sublines that name no page of their own. The terminal draws the
/// rail itself over its figures, which says all of it already.
pub fn head(r: &Rail, e: Pick) -> Vec<Part> {
    let (label, count) = match e {
        Pick::Node(n) => (n.label.full().to_string(), n.count.clone()),
        Pick::Link(l) => (l.label.full().to_string(), l.count.map(|c| c.to_string())),
    };
    let t = e.tone();
    let mut out: Vec<Part> = snapshot(r).into_iter().collect();
    out.push(Part::Line {
        runs: vec![
            Run::new(&label, Tone::Head),
            Run::new(count.as_deref().unwrap_or("-"), t),
            Run::new(e.word(), if t == Tone::Plain { Tone::Dim } else { t }),
        ],
    });
    if let Pick::Node(n) = e {
        out.extend(subs(n));
    }
    out
}

/// What a state lists under its panel besides its items: the merge queue, under "on a PR". The web
/// draws it on Flow's Work, the terminal under the open entry's figures.
pub fn under(n: &Node) -> Vec<Part> {
    let queue = n.merge_queue.as_ref();
    queue.map_or_else(Vec::new, |(q, now)| q.parts(*now))
}

/// Why it stopped, its question, its path and owner, its facts, the loops and exits that leave it
/// and its problems. `marked` is the problem the terminal's cursor is on; the web has none.
pub fn figures(e: Pick, marked: Option<usize>) -> Vec<Part> {
    let mut out = stop(&e);
    let question = match e {
        Pick::Node(n) => &n.question,
        Pick::Link(l) => &l.question,
    };
    out.extend(question.iter().map(|q| Part::line(q.full(), Tone::Plain)));
    if let Pick::Link(l) = e {
        out.extend(switch_keys(l));
    }
    out.extend(facts(&e));
    if let Pick::Node(n) = e {
        out.extend(moves(n));
    }
    out.extend(problem_fold(&e, marked));
    out
}
