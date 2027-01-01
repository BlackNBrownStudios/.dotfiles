//! Releases > Timeline described once (`view`): which project and window it draws, the pickers
//! (agent-web's `rel-flow` control, the terminal's keys), the marks' legend, what the window
//! clipped and what could not be read, then the CI lanes and the Release lanes of `lanes::build`.

use serde::Serialize;

use crate::display::Shown;
use crate::lanes::{Flow, MARKS};
use crate::view::{clock, Ctl, Head, Lanes, Part, Section, Tone};

/// What agent-web's Timeline reads: the choices its pickers offer, and the page.
#[derive(Serialize, Debug)]
pub struct FlowRead {
    pub project: String,
    /// A `lanes::WINDOWS` name, or the day pair drawn.
    pub window: String,
    /// How many days back the runs ledger reaches: the day pickers' floor.
    pub keep_days: i64,
    pub projects: Vec<String>,
    pub windows: Vec<&'static str>,
    pub page: Vec<Section>,
}

/// The Timeline's read for agent-web: `f`'s pickers and its page.
pub fn flow_read(f: Flow, now: i64) -> FlowRead {
    FlowRead {
        project: f.project.clone(),
        window: f.window.clone(),
        keep_days: f.keep_days,
        projects: f.projects.clone(),
        windows: f.windows.clone(),
        page: flow(f, now),
    }
}

/// The Timeline page: one `swimlanes` section, its head naming the project, window and how many
/// projects the picker holds, then the CI and the Release lanes over one axis.
pub fn flow(f: Flow, now: i64) -> Vec<Section> {
    let says = format!(
        "{}, window {}, {} projects",
        f.project,
        f.window,
        f.projects.len()
    );
    let mut parts = vec![
        Part::Ctl(Ctl::new("rel-flow", &f.project)),
        Part::Keys {
            keys: "[ ] project  w window",
        },
        Part::Legend { marks: &MARKS },
    ];
    let clipped = (!f.clipped.is_empty()).then_some(&f.clipped);
    for (label, value, text) in clipped
        .into_iter()
        .map(|s| ("Timeline window", "Clipped", s))
        .chain(
            f.errors
                .iter()
                .map(|s| ("Timeline sources", crate::reading::NOT_READ, s)),
        )
    {
        parts.push(Part::Tiles {
            tiles: vec![crate::view::Tile::figure(label, value, Tone::Warn).noted(text.full())],
        });
    }
    let (from, to) = axis(&f, now);
    for (name, lanes, empty) in [
        ("CI", f.ci, f.ci_empty),
        ("Release", f.release, f.release_empty),
    ] {
        parts.push(Part::Lanes(Box::new(Lanes {
            name: Shown::title(name),
            t0: f.t0,
            t1: f.t1,
            from: from.clone(),
            to: to.clone(),
            marks: &MARKS,
            lanes,
            empty,
        })));
    }
    vec![Section {
        id: "swimlanes",
        head: Some(Head::new("Timeline", Tone::Plain, Some(&says))),
        parts,
    }]
}

/// The axis's two ends as the terminal words them: a window that runs to now ends `now`, a day
/// pair that ended before it on its last day's last minute (`t1` is the next midnight).
fn axis(f: &Flow, now: i64) -> (String, String) {
    let to = if f.t1 + 60 >= now {
        "now".to_string()
    } else {
        clock(f.t1 - 60, now)
    };
    (clock(f.t0, now), to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::Lane;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn the_timeline_says_its_project_and_window_warns_what_it_clipped_and_draws_both_lane_sets() {
        let f = Flow {
            project: "flowprobe".into(),
            window: "7d".into(),
            projects: vec!["flowprobe".into(), "other".into()],
            clipped: Shown::note("the ledger keeps 30 days"),
            t0: NOW - 7 * 86_400,
            t1: NOW,
            ci: vec![Lane::default()],
            release_empty: Shown::note("no release joins"),
            ..Flow::default()
        };
        let s = &flow(f, NOW)[0];
        let says = s.head.as_ref().unwrap().says.as_ref().unwrap();
        assert_eq!(says.full(), "flowprobe, window 7d, 2 projects");
        assert!(s.parts.iter().any(
            |p| matches!(p, Part::Tiles { tiles } if tiles[0].tone == Tone::Warn && tiles[0].sub[0].text.full() == "the ledger keeps 30 days")
        ));
        let lanes: Vec<(&str, usize, &str, &str)> = s
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Lanes(l) => {
                    Some((l.name.full(), l.lanes.len(), l.empty.full(), l.to.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            lanes,
            [
                ("CI", 1, "", "now"),
                ("Release", 0, "no release joins", "now")
            ]
        );
    }

    #[test]
    fn a_day_pair_that_ended_ends_its_axis_on_its_last_minute() {
        let f = Flow {
            t0: NOW - 3 * 86_400,
            t1: NOW - 2 * 86_400,
            ..Flow::default()
        };
        assert_eq!(axis(&f, NOW).1, clock(f.t1 - 60, NOW));
    }
}
