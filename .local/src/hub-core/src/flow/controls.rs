//! Flow's dispatch link panel described once for both hubs: "Dispatch now" (the lease holder's
//! last pass, its hold, the queue's counts, each limit it judged with the binding one marked, and
//! the projects dispatch leaves waiting), then the controls dispatch reads: the registry groups
//! `settings_page::DISPATCH_GROUPS` names, drawn by each hub's Settings drawer where the
//! `settings-group` control stands, and each project's dispatch switch and focus. The writers (a
//! setting, a project's switch or focus) go through the action table, reached by the hubs'
//! controls. The fleet-wide switch is the dispatch hold on the rail, not a row here.

use agent_core::fmt;
use fleet_base::clock;

use crate::dispatch_now::{DispatchNow, Limit, Waiting};
use crate::display::Shown;
use crate::pass_health::Pass;
use crate::settings_page::ProjectRow;
use crate::table::Summary;
use crate::view::{Cell, Col, Ctl, Flip, Head, Opt, Part, Row, Run, Section, Table, Tile, Tone};

pub const NOW_ID: &str = "dispatch-now";
pub const LIMITS_ID: &str = "dispatch-limits";
pub const WAITING_ID: &str = "dispatch-waiting";
pub const CONTROLS_ID: &str = "dispatch-controls";
pub const PROJECTS_ID: &str = "flow-dp";
pub const PROJECTS_PRE: &str = "dp";
pub const PROJECTS_HINT: &str = "search, or dispatch:off";

/// A project's dispatch switch; `flip.to` is the state a click commits (`true`: on).
pub const DISPATCH_SWITCH: &str = "gate-dispatch";
/// A project's focus pick: its `opts` are the choices, the one in force `on`.
pub const FOCUS_PICK: &str = "project-focus";
/// A waiting project's name: the web puts it in the switch table's search.
pub const FIND: &str = "dispatch-find";

/// An outcome's tone by its class in agent-proof.sh: a waiting pass is amber, a failed one red.
fn outcome_tone(outcome: &str) -> Tone {
    if agent_core::verdicts::is_bad(outcome) {
        Tone::Bad
    } else if agent_core::verdicts::is_wait(outcome) {
        Tone::Warn
    } else {
        Tone::Plain
    }
}

/// The last pass: its outcome (or stop) in its tone, then the holder, when, how long; under it the
/// gate that held it and its slowest step.
fn pass(p: &Pass, now: i64) -> Vec<Part> {
    let when = p.epoch.map_or("time unknown".to_string(), |e| {
        format!("{}, {} ago", clock::local_clock(e), fmt::age(now - e))
    });
    let (word, tone, verb, extra) = if p.stopped {
        let extra = if p.red {
            format!(", {} in a row", p.stops_in_row)
        } else if p.stale {
            ", none ended since".to_string()
        } else {
            String::new()
        };
        ("stopped", Tone::warn_if(!p.red, Tone::Bad), "at", extra)
    } else {
        let word = p.outcome.as_deref().unwrap_or("no outcome");
        let extra = if p.started > 0 {
            format!(", started {}", p.started)
        } else {
            String::new()
        };
        (word, outcome_tone(word), "ran", extra)
    };
    let says = format!(
        "{}, {when}, {verb} {}{extra}",
        p.host,
        fmt::dur_secs(p.secs as f64)
    );
    let mut out = vec![Part::Line {
        runs: vec![Run::new(word, tone), Run::new(&says, Tone::Dim)],
    }];
    let slow = p.slowest.as_ref().map(|s| {
        format!(
            "slowest step {} {}",
            s.name.full(),
            fmt::dur_secs(s.secs as f64)
        )
    });
    let why: Vec<&str> = [Some(p.gate.full()), slow.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    if !why.is_empty() {
        out.push(Part::line(&why.join("; "), Tone::Plain));
    }
    out
}

/// `-` for a count agent-queue did not send, never a zero.
fn count(n: Option<usize>) -> String {
    n.map_or("-".into(), |n| n.to_string())
}

/// One queue count as a tile; a warn tone hues the figure.
fn count_tile(label: &str, value: String, tone: Tone) -> Tile {
    Tile {
        label: Shown::name(label),
        value: Shown::name(&value),
        hue: "c-other",
        tone,
        ..Tile::default()
    }
}

fn limit(l: &Limit) -> Row {
    let tone = |t: Tone| Tone::warn_if(l.binding, t);
    let or_dash = |s: Option<&Shown>| {
        s.map(Shown::full)
            .filter(|s| !s.is_empty())
            .unwrap_or("-")
            .to_string()
    };
    let last = if l.binding {
        Cell {
            tip: Some(Shown::note("what held the last pass")),
            ..Cell::tone("binding", Tone::Warn)
        }
    } else {
        Cell::tone(l.note.full(), Tone::Dim)
    };
    Row::of(vec![
        Cell::tone(l.label.full(), tone(Tone::Head)),
        Cell::tone(l.now.full(), tone(Tone::Plain)),
        Cell::tone(&or_dash(Some(&l.cap)), tone(Tone::Dim)),
        Cell::tone(&or_dash(l.room.as_ref()), tone(Tone::Dim)),
        last,
    ])
}

/// Each limit the pass judged, the binding one amber and marked.
fn limits(ls: &[Limit]) -> Table {
    Table {
        id: LIMITS_ID,
        head: Some(Head {
            count: Some(ls.len().to_string()),
            ..Head::new("Limits", Tone::Plain, None)
        }),
        cols: vec![
            Col::new("limit", "limit", false, 0),
            Col::new("now", "now", true, 0).named(),
            Col::new("cap", "cap", true, 2).named(),
            Col::new("room", "room", true, 1),
            Col::new("note", "", false, 3).flex(12),
        ],
        rows: ls.iter().map(limit).collect(),
        empty: Some(Shown::note_kept("The last pass judged no limit.")),
        ..Table::default()
    }
}

fn waiting_row(w: &Waiting) -> Row {
    let off = w.dispatch == "off";
    Row::of(vec![
        Cell::tone(&w.project, Tone::Head),
        Cell {
            tip: off.then(|| Shown::note("starts none of its rows")),
            ..Cell::tone(&w.dispatch, Tone::warn_if(off, Tone::Dim))
        },
        Cell {
            ctl: Some(Ctl::new(FIND, &w.project)),
            ..Cell::tone(&w.open.to_string(), Tone::Dim)
        },
    ])
}

/// The projects dispatch does not take now, the most open rows first; none is no table.
fn waiting(ws: &[Waiting]) -> Table {
    Table {
        id: WAITING_ID,
        head: Some(Head {
            count: Some(ws.len().to_string()),
            ..Head::new("Not taken now", Tone::Plain, None)
        }),
        cols: vec![
            Col::new("project", "project", false, 0),
            Col::new("dispatch", "dispatch", false, 1),
            Col::new("open", "open", true, 2),
        ],
        rows: ws.iter().map(waiting_row).collect(),
        ..Table::default()
    }
}

fn queue_counts(d: &DispatchNow) -> Part {
    match (&d.counts, &d.counts_error) {
        (Some(c), _) => Part::Tiles {
            tiles: vec![
                count_tile("Ready", count(c.ready), Tone::Plain),
                count_tile(
                    "Held by a gate",
                    count(c.held),
                    Tone::warn_if(c.held.is_some_and(|n| n > 0), Tone::Plain),
                ),
                count_tile(
                    "Waiting on an ask",
                    c.asks.to_string(),
                    Tone::warn_if(c.asks > 0, Tone::Plain),
                ),
            ],
        },
        (None, Some(e)) => Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Queue", crate::reading::NOT_READ, Tone::Bad)
                    .noted(e.full()),
            ],
        },
        (None, None) => Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Queue", crate::reading::NOT_READ, Tone::Bad)
                    .noted("The queue was not read."),
            ],
        },
    }
}

/// "Dispatch now": each source that failed says so in its own line and leaves the rest drawn.
pub fn now(d: &DispatchNow, at: i64) -> Section {
    let mut parts = match (&d.pass_error, &d.last_pass) {
        (Some(e), _) => vec![Part::Tiles {
            tiles: vec![crate::view::Tile::figure(
                "Last pass",
                crate::reading::NOT_READ,
                Tone::Bad,
            )
            .noted(e.full())],
        }],
        (None, Some(p)) => pass(p, at),
        (None, None) => vec![Part::line(
            "No dispatch pass is recorded in the dispatch store.",
            Tone::Plain,
        )],
    };
    if let Some(h) = &d.held {
        parts.push(Part::Tiles {
            tiles: vec![crate::view::Tile::figure("Dispatch", "Held", Tone::Warn).noted(h.full())],
        });
    }
    parts.push(queue_counts(d));
    parts.push(match &d.limits_error {
        Some(e) => Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Limits", crate::reading::NOT_READ, Tone::Bad)
                    .noted(&format!("Limits: {}", e.full())),
            ],
        },
        None => Part::table(limits(&d.limits)),
    });
    match &d.waiting_error {
        Some(e) => parts.push(Part::Tiles {
            tiles: vec![crate::view::Tile::figure(
                "Waiting projects",
                crate::reading::NOT_READ,
                Tone::Bad,
            )
            .noted(&format!("Not taken now: {}", e.full()))],
        }),
        None if !d.waiting.is_empty() => parts.push(Part::table(waiting(&d.waiting))),
        None => {}
    }
    Section {
        id: NOW_ID,
        head: Some(Head::new(
            "Dispatch now",
            Tone::warn_if(d.held.is_some(), Tone::Plain),
            None,
        )),
        parts,
    }
}

/// A project's focus choices: normal, or focus for a length (`focus_hours`, besides notes'
/// default). A focus in force reads as its end, `keep`.
fn focus(r: &ProjectRow, hours: &[u32]) -> Ctl {
    let on = r.prio == "focus";
    let until = until(r);
    let mut opts = vec![
        Opt::new("normal", "normal", !on),
        if on {
            Opt::new("keep", &format!("focus until {until}"), true)
        } else {
            Opt::new("focus", "focus", false)
        },
    ];
    opts.extend(
        hours
            .iter()
            .map(|h| Opt::new(&format!("focus:{h}"), &format!("focus {h}h"), false)),
    );
    Ctl {
        opts,
        ..Ctl::new(FOCUS_PICK, &r.label())
    }
}

/// When a project's focus ends, `?` when notes gives no end.
fn until(r: &ProjectRow) -> &str {
    if r.focus_until.is_empty() {
        "?"
    } else {
        &r.focus_until
    }
}

/// One project's stage, dispatch switch and focus.
fn project(r: &ProjectRow, hours: &[u32]) -> Row {
    let on = r.dispatch == "on";
    let focused = r.prio == "focus";
    Row::of(vec![
        Cell::tone(&r.label(), Tone::Head),
        Cell::tone(if r.stage.is_empty() { "-" } else { &r.stage }, Tone::Dim),
        Cell {
            ctl: Some(Ctl {
                flip: Some(Flip {
                    to: !on,
                    confirm: false,
                }),
                ..Ctl::new(DISPATCH_SWITCH, &r.label())
            }),
            ..Cell::tone(&r.dispatch, Tone::warn_if(!on, Tone::Plain))
        },
        Cell {
            ctl: Some(focus(r, hours)),
            ..Cell::tone(
                &if focused {
                    format!("until {}", until(r))
                } else {
                    "-".into()
                },
                Tone::warn_if(focused, Tone::Dim),
            )
        },
    ])
}

/// Each project's dispatch (off: dispatch starts none of its rows) and focus (its release windows
/// run as sprints until it ends).
pub fn projects(rows: &[&ProjectRow], total: usize, view: Option<Summary>, hours: &[u32]) -> Table {
    // A hub that passes fewer rows than there are (the terminal's cut, no view) says so.
    let empty = if view.is_none() && total > rows.len() {
        format!("None of the {total} projects has dispatch off or a focus.")
    } else {
        "No project is set up.".to_string()
    };
    Table {
        pre: PROJECTS_PRE,
        id: PROJECTS_ID,
        hint: PROJECTS_HINT,
        view,
        cols: vec![
            Col::new("project", "project", false, 0),
            Col::new("stage", "stage", false, 3),
            Col::new("dispatch", "dispatch", false, 1),
            Col::new("focus", "focus", false, 2),
        ],
        rows: rows.iter().map(|r| project(r, hours)).collect(),
        empty: Some(Shown::note_kept(&empty)),
        ..Table::default()
    }
}

/// The registry rows' control: its target is the `inner` panel (`settings_page::inner_of`).
pub const REGISTRY: &str = "settings-group";

/// The controls: the registry rows, then the projects (`total` of them before any view), or why
/// they were not read.
pub fn controls(
    rows: &[&ProjectRow],
    total: usize,
    error: Option<&Shown>,
    view: Option<Summary>,
    hours: &[u32],
) -> Section {
    let mut parts = vec![Part::Ctl(Ctl::new(REGISTRY, "dispatch"))];
    parts.push(match error {
        Some(why) => Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Projects", crate::reading::NOT_READ, Tone::Bad)
                    .noted(&format!("Projects: {}", why.full())),
            ],
        },
        None => Part::table(projects(rows, total, view, hours)),
    });
    Section {
        id: CONTROLS_ID,
        head: Some(Head {
            count: error.is_none().then(|| format!("{total} projects")),
            ..Head::new("Controls", Tone::Plain, None)
        }),
        parts,
    }
}

#[cfg(test)]
mod tests;
