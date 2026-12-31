//! Log's Changes section described once (`view`): fleet-state's transitions from watch.log over
//! the last day, newest first. hub-tui draws it with `pagedraw.rs`, agent-web with `page.js`.

use crate::boards::Transition;
use crate::display::Shown;
use crate::layout::FOLD_ROWS;
use crate::table::PhoneTable;
use crate::view::{Cell, Col, Opt, Part, Row, Section, Switch, Table, Tone};
use crate::vocab::Vocab;
use chrono::NaiveDateTime;

/// How far back the feed reaches.
pub const HOURS: i64 = 24; // mechanism: the section is "the last day" by definition, as Actions keeps ACTIONS_HOURS; older lines are the Day tab's

/// Fields that move on almost every tick; a line that changes only these is listed with `noisy`.
const NOISY: [&str; 2] = ["sync", "tree"];

/// The transitions the feed lists, newest first: those of the last `HOURS` before `now` (watch.log
/// writes the host's local `YYYY-MM-DD HH:MM`, so the cut is a string compare), and a line that
/// changes only `NOISY` fields only when `noisy`.
pub fn kept(all: &[Transition], noisy: bool, now: NaiveDateTime) -> Vec<&Transition> {
    let from = (now - chrono::Duration::hours(HOURS))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    all.iter()
        .rev()
        .filter(|t| t.ts >= from)
        .filter(|t| {
            noisy || t.kind != "change" || t.fields.iter().any(|f| !NOISY.contains(&f.as_str()))
        })
        .collect()
}

/// The section: the switch for the noisy lines, then the first `FOLD_ROWS` of `kept` and how many
/// older ones it leaves out. `today` is `YYYY-MM-DD`: a line from today shows its time alone.
/// `vocab` is the state document's: a line into a finished bucket reads ok.
pub fn feed(kept: &[&Transition], noisy: bool, today: &str, vocab: &Vocab) -> Section {
    let opt = |pick: &str, name: &str, on: bool| Opt {
        pick: pick.into(),
        name: Shown::note(name),
        on,
    };
    let left = kept.len().saturating_sub(FOLD_ROWS);
    Section {
        id: "changes",
        head: None,
        parts: vec![
            Part::Switch(Switch {
                label: "show",
                key: "noisy",
                opts: vec![
                    opt("", "stage changes", !noisy),
                    opt("1", "sync and tree too", noisy),
                ],
                hotkey: "s",
            }),
            Part::table(Table {
                id: "changes",
                empty: Some(Shown::note("No changes in the last day.")),
                cols: CHANGES.roled(vec![
                    Col::new("when", "when", false, 1),
                    Col::new("session", "session", false, 2).capped(28),
                    Col::new("what", "what", false, 0).flex(20),
                ]),
                rows: kept
                    .iter()
                    .take(FOLD_ROWS)
                    .map(|t| row(t, today, vocab))
                    .collect(),
                more: (left > 0).then(|| Shown::note_kept(&format!("+{left} older"))),
                ..Table::default()
            }),
        ],
    }
}

/// Log's Changes table: what changed titles the card, with when and which session.
pub(crate) const CHANGES: PhoneTable = PhoneTable {
    columns: &["when", "session", "what"],
    lead: "what",
    glance: &["when", "session"],
    status: "",
};

fn row(t: &Transition, today: &str, vocab: &Vocab) -> Row {
    let when = match t.ts.split_once(' ') {
        Some((d, hm)) if d == today => hm,
        _ => t.ts.get(5..).unwrap_or(&t.ts),
    };
    let session = t.target.split_once('/').map_or(&*t.target, |(_, r)| r);
    Row::of(vec![
        Cell::tone(when, Tone::Dim),
        Cell {
            tip: Some(Shown::note_kept(&t.target)),
            ..Cell::new(session)
        },
        Cell::tone(&what(t), stage(t.to.as_deref(), vocab)),
    ])
}

/// The line's words: a stage change leads with `FROM -> TO`, a new session with `new TO`, each
/// followed by the rest of the line; anything else as logged.
fn what(t: &Transition) -> String {
    let lead = match (t.kind, t.from.as_deref(), t.to.as_deref()) {
        ("change", Some(from), Some(to)) => format!("{from} -> {to}"),
        ("new", _, Some(to)) => format!("new {to}"),
        _ => return t.log_line.clone(),
    };
    let said = match t.kind {
        "new" => format!("new: {}", t.to.as_deref().unwrap_or("")),
        _ => format!("stage {lead}"),
    };
    let rest = [format!(", {said}"), format!("{said}, "), said]
        .iter()
        .find(|s| t.log_line.contains(s.as_str()))
        .map_or(t.log_line.clone(), |s| {
            t.log_line.replacen(s.as_str(), "", 1)
        });
    format!("{lead} {}", rest.trim()).trim_end().to_string()
}

/// Where a line went: into a finished bucket is ok (the vocab says which), a line with no stage
/// is dim.
fn stage(to: Option<&str>, vocab: &Vocab) -> Tone {
    match to {
        Some(b) if vocab.finished(b) => Tone::Ok,
        Some(_) => Tone::Plain,
        None => Tone::Dim,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boards::parse_transition;

    fn vocab() -> Vocab {
        Vocab::from_state(&serde_json::json!({"vocab": {"finished": ["DONE"]}}))
    }

    fn log(lines: &[&str]) -> Vec<Transition> {
        lines.iter().filter_map(|l| parse_transition(l)).collect()
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn table(s: &Section) -> &Table {
        s.parts
            .iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .unwrap()
    }

    const LOG: [&str; 4] = [
        "2026-11-02 09:00  hub/dotfiles:2  new: WORKING (busy)",
        "2026-11-03 11:50  hub/dotfiles:1  new: NEEDS (1 pending ask(s))",
        "2026-11-03 12:00  hub/dotfiles:1  sync 0 -> 1",
        "2026-11-03 12:06  lab/unity-core-playground-agent-10:1  stage NEEDS -> WORKING (busy)",
    ];

    #[test]
    fn the_last_day_newest_first_and_a_sync_only_line_only_when_asked() {
        let all = log(&LOG);
        let now = at("2026-11-03 12:30");
        let quiet: Vec<&str> = kept(&all, false, now).iter().map(|t| &*t.ts).collect();
        assert_eq!(quiet, ["2026-11-03 12:06", "2026-11-03 11:50"]);
        assert_eq!(kept(&all, true, now).len(), 3);
    }

    #[test]
    fn a_stage_change_reads_from_to_and_a_finished_one_reads_ok() {
        let all = log(&LOG);
        let k = kept(&all, false, at("2026-11-03 12:30"));
        let s = feed(&k, false, "2026-11-03", &vocab());
        let t = table(&s);
        let first = &t.rows[0].cells;
        assert_eq!(first[0].value, "12:06");
        assert_eq!(first[1].value, "unity-core-playground-agent-10:1");
        assert_eq!(first[2].value, "NEEDS -> WORKING (busy)");
        let ci =
            log(&["2026-11-03 12:10  hub/a:1  ci pass -> fail, stage WORKING -> STALLED (idle)"]);
        assert_eq!(what(&ci[0]), "WORKING -> STALLED ci pass -> fail (idle)");
        assert_eq!(t.rows[1].cells[2].value, "new NEEDS (1 pending ask(s))");
        assert_eq!(t.rows[1].cells[2].tone, Tone::Plain);
        let done = log(&["2026-11-03 12:20  hub/a:1  stage WORKING -> DONE (landed)"]);
        let d = feed(
            &done.iter().collect::<Vec<_>>(),
            false,
            "2026-11-03",
            &vocab(),
        );
        assert_eq!(table(&d).rows[0].cells[2].tone, Tone::Ok);
        assert!(t.more.is_none());
        let Part::Switch(sw) = &s.parts[0] else {
            panic!("switch first")
        };
        assert!(sw.opts[0].on && !sw.opts[1].on);
    }

    #[test]
    fn past_a_fold_of_rows_it_says_how_many_are_older() {
        let lines: Vec<String> = (0..FOLD_ROWS + 3)
            .map(|i| format!("2026-11-03 10:{:02}  hub/s:{i}  new: WORKING", i % 60))
            .collect();
        let all: Vec<Transition> = lines.iter().filter_map(|l| parse_transition(l)).collect();
        let k = kept(&all, false, at("2026-11-03 12:00"));
        let t = feed(&k, false, "2026-11-04", &vocab());
        let t = table(&t);
        assert_eq!(t.rows.len(), FOLD_ROWS);
        assert_eq!(t.rows[0].cells[0].value, "11-03 10:52");
        assert_eq!(t.more.as_ref().map(Shown::full), Some("+3 older"));
    }
}
