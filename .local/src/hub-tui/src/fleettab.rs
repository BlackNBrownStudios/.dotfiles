//! Sessions' Runners and Shepherd inner tabs. The Runners list and one runner's page are
//! hub-core's `fleet::page` sections (the same ones agent-web's Runners draws), drawn by
//! `pagedraw` in app/draw.rs; this file keeps the rows j/k step through and the Shepherd page.
//! Named apart from `fleet.rs`, which is the sessions' watch page.

use hub_core::boards::Due;
use hub_core::display::Shown;
use hub_core::fleet::page::{self as fleet, RUNNERS_ID};
use hub_core::fleet::runner::Runner;
use hub_core::fleet::who::Who;
use hub_core::fleet::Fleet;
use hub_core::shepherd::Card;
use ratatui::text::Line;

use crate::datatable::{DataTable, ROW};
use crate::fit::{cell, clip_line, Table};
use crate::fmt::{heading, Palette};
use crate::pagedraw::{Draw, Keyed};
use agent_core::fmt::dur_secs;

/// A page's lines and the line each of its sections (and the picked row, `ROW`) starts on.
type Page = (Vec<Line<'static>>, Vec<(&'static str, usize)>);

/// The rows as shown: the table's query, state and sort applied. j/k step through these and
/// Enter opens the one selected.
pub fn shown<'a>(f: &'a Fleet, t: &DataTable) -> Vec<&'a Who> {
    t.view.apply(&f.who)
}

/// The Runners inner tab: hub-core's list, every row drawn and the one j/k picked (`t.sel`)
/// reversed, with the line it sits on as `ROW` so the app keeps it in view.
pub fn runners(f: &Fleet, t: &DataTable, p: Palette, now: i64, w: usize) -> Page {
    let draw = Draw {
        fold: usize::MAX,
        cursor: Some((RUNNERS_ID, t.sel)),
        keyed: Some(Keyed {
            id: RUNNERS_ID,
            typing: t.typing.as_deref(),
            keys: "/ query  f state  s/S sort  x clear",
        }),
        ..Draw::plain(p, w)
    };
    let (l, mut at) = draw.page(&fleet::runners_page(f, &t.view, now));
    at.extend(draw.at.get().map(|r| (ROW, r)));
    (l, at)
}

/// One runner's page (`hub tab 'sessions runners <runner>'`, Enter on a Runners row): hub-core's
/// sections with every list whole (the page scrolls; hub-core keeps the judges' newest), or the
/// read's error over the page's keys.
pub fn runner(r: Result<&Runner, &String>, p: Palette, now: i64, w: usize) -> Page {
    match r {
        Ok(r) => Draw {
            fold: usize::MAX,
            ..Draw::plain(p, w)
        }
        .page(&fleet::runner_page(r, &Default::default(), now)),
        Err(e) => (
            vec![
                clip_line(Line::styled(e.clone(), p.warn()), w),
                Line::styled(format!("  {}", fleet::PAGE_KEYS), p.dim()),
            ],
            vec![],
        ),
    }
}

/// Sessions' Shepherd inner tab: the pass card (`fleet-shepherd stats`, worded by hub-core's
/// `shepherd::Card`, the words the web tab draws), `fleet-shepherd`'s ledger, who holds the pass
/// lease and when it took it, then each line due with its role, how long it has waited, and
/// whether the last pass left it unhandled. The pass's rundowns are Reports' Rundowns.
pub fn shepherd_page(
    d: &Due,
    pass: Option<&Result<Card, String>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let lease = match (&d.lease_holder, d.lease_at) {
        (Some(h), Some(at)) => format!(
            "lease {h}, taken {} ago",
            dur_secs((now - at as i64) as f64)
        ),
        (Some(h), None) => format!("lease {h}"),
        _ => "no pass holds the lease".into(),
    };
    let mut out = pass_card(pass, p, w);
    out.push(clip_line(
        heading("SHEPHERD", format!("  {} due, {lease}", d.due.len()), p),
        w,
    ));
    if d.due.is_empty() {
        out.push(Line::styled("Nothing due.", p.dim()));
    } else {
        let rows = d
            .due
            .iter()
            .map(|l| {
                vec![
                    cell(
                        if l.role.is_empty() {
                            "-".into()
                        } else {
                            l.role.clone()
                        },
                        p.dim(),
                    ),
                    match l.first_seen {
                        0 => "-".into(),
                        t => dur_secs((now - t as i64) as f64).into(),
                    },
                    if l.unhandled {
                        cell(format!("unhandled: {}", l.ledger_line), p.warn())
                    } else {
                        l.ledger_line.clone().into()
                    },
                ]
            })
            .collect();
        out.extend(
            Table {
                header: vec!["ROLE", "WAITING", "LINE"],
                rows,
                keep: vec![2, 0, 1],
                flex: Some(2),
                flexmin: 12,
                right: vec![1],
                cap: vec![(0, 18)],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
    }
    out.push(clip_line(
        Line::styled("The pass's rundowns: Reports > Rundowns.", p.dim()),
        w,
    ));
    out
}

/// The pass card's lines: its flags amber, then what runs now, the last verdict and the day's counts.
fn pass_card(pass: Option<&Result<Card, String>>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let c = match pass {
        None => {
            return vec![clip_line(
                Line::styled("Reading fleet-shepherd stats.", p.dim()),
                w,
            )]
        }
        Some(Err(e)) => {
            return vec![clip_line(
                Line::styled(format!("fleet-shepherd stats gave nothing: {e}."), p.warn()),
                w,
            )]
        }
        Some(Ok(c)) => c,
    };
    let mut out = vec![clip_line(heading("PASS", String::new(), p), w)];
    if !c.flags.is_empty() {
        out.push(clip_line(
            Line::styled(Shown::joined(&c.flags, ", "), p.warn()),
            w,
        ));
    }
    if !c.why.is_empty() {
        out.push(clip_line(Line::raw(c.why.full().to_string()), w));
    }
    let now = if c.attach.is_empty() {
        c.now.full().to_string()
    } else {
        format!("{} {}", c.now.full(), c.attach)
    };
    out.push(clip_line(Line::raw(now), w));
    out.push(clip_line(Line::raw(c.last.full().to_string()), w));
    out.push(clip_line(
        Line::styled(c.totals.full().to_string(), p.dim()),
        w,
    ));
    out.push(Line::raw(""));
    out
}

#[cfg(test)]
pub mod tests;
