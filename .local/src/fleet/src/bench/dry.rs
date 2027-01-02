//! dry_room_h: how long dispatch has had more free run units than work to fill them, and what the rows that
//! cannot start wait on. queue-starved and ready_unstarted_h read work that does not start; with no work both
//! read healthy: from 23:00 on 2026-12-31 the fleet had 15 to 23 units free and 2 to 6 items to run for 20
//! hours, and nothing paged (ar-13498). The sources are ready.rs's, and the sightings `DIR/chain.dry.tsv`.

use crate::bench::orphans::{self, Sight};
use crate::bench::ready::{hours, ready_rows, room, Inputs};
use agent_core::board_count::{says, ASK, NEXT, OFF_BOARD, STARTED};
use fleet_base::json::{self, Value};

/// How many reasons, and how many asks, the line names, the ones most rows wait on first.
// mechanism: what fits on a page.
const NAMED: usize = 3;

/// The last room read's free units and the units there is work for: what its runnable queue items take (a
/// heavy one 2) and one for each ready row not queued yet. None when a source could not be read.
fn room_and_work(i: &Inputs) -> Option<(f64, f64)> {
    let units = i.room.as_ref()?.at("units").as_f64()?;
    Some((room(i)?, units + ready_rows(i)?.len() as f64))
}

/// The hours the room has been dry, 0 when it is not or while `held` (someone stopped dispatch on purpose);
/// `keep` as orphans::seen takes it.
fn dry_hours(i: &Inputs, held: bool, keep: Option<u64>) -> Result<Option<f64>, String> {
    let Some((free, work)) = room_and_work(i) else {
        return Ok(None);
    };
    let rows: Vec<String> = (free > work && !held)
        .then(|| "dry".into())
        .into_iter()
        .collect();
    let s = Sight {
        dir: i.dir,
        name: "dry",
        now: i.now,
        gap: i.gap,
        grace: 0,
    };
    let seen = orphans::seen(&s, &rows, keep)?;
    Ok(Some(seen.first().map_or(0.0, |(_, f)| hours(i.now, *f))))
}

/// The dry_room_h line, `?` when a source could not be read. It keeps the sightings, waiting `wait` seconds
/// for their lock.
pub fn chain_line(i: &Inputs, held: bool, wait: u64) -> Result<String, String> {
    let h = dry_hours(i, held, Some(wait))?.map_or("?".into(), json::num);
    Ok(format!("dry_room_h={h}\n"))
}

/// The rows that cannot start: those on a sheet's Tasks and those parked in its Waiting, which carry no
/// `state`. A project that is off is left out, as no answer there gives dispatch work.
fn stuck(state: &Value) -> Vec<&Value> {
    let rows = state.at("rows").items().iter();
    rows.chain(state.at("waiting").items())
        .filter(|r| !matches!(r.str_at("group"), "" | STARTED | NEXT | OFF_BOARD))
        .collect()
}

/// Why a row cannot start, in the words every surface uses; a date alone has none there without its day.
fn why(row: &Value) -> &str {
    match row.str_at("reason") {
        "date" => "waiting for a set date",
        reason => says(reason),
    }
}

/// Adds to `out` the asks `row` waits on, its own or those of the rows it waits behind, each once. `seen` holds
/// the rows already followed, so two that wait on each other end.
fn asks_behind<'a>(
    row: &'a Value,
    stuck: &[&'a Value],
    seen: &mut Vec<&'a str>,
    out: &mut Vec<&'a str>,
) {
    let on = row.str_at("on").split(", ").filter(|o| !o.is_empty());
    match row.str_at("reason") {
        ASK => out.extend(on),
        "row" => {
            for key in on {
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                if let Some(next) = stuck.iter().find(|r| r.str_at("key") == key) {
                    asks_behind(next, stuck, seen, out);
                }
            }
        }
        _ => {}
    }
}

/// `names` counted, the most first and a tie by name.
fn tally(names: impl Iterator<Item = String>) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for n in names {
        match out.iter_mut().find(|(k, _)| *k == n) {
            Some(slot) => slot.1 += 1,
            None => out.push((n, 1)),
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Past `bound` hours, `RED dry: ...`, which keys the red and so holds no counts, and the `reason:` line the
/// watch's page carries: the units free, the work there is, and what the rest waits on, with the asks that
/// hold the most rows.
pub fn reds(i: &Inputs, held: bool, bound: f64) -> Result<String, String> {
    if dry_hours(i, held, None)?.is_none_or(|h| h <= bound) {
        return Ok(String::new());
    }
    let (Some((free, work)), Some(state)) = (room_and_work(i), i.state.as_ref()) else {
        return Ok(String::new());
    };
    let stuck = stuck(state);
    let top = |names: Vec<String>, line: fn(&str, usize) -> String| {
        let most = tally(names.into_iter());
        let most: Vec<String> = most.iter().take(NAMED).map(|(k, n)| line(k, *n)).collect();
        most.join(", ")
    };
    let on = top(
        stuck.iter().map(|r| why(r).to_string()).collect(),
        |k, n| format!("{n} {k}"),
    );
    let mut asks = Vec::new();
    for r in &stuck {
        let mut on = Vec::new();
        asks_behind(r, &stuck, &mut vec![r.str_at("key")], &mut on);
        on.sort_unstable();
        on.dedup();
        asks.extend(on.into_iter().map(str::to_string));
    }
    let asks = top(asks, |k, n| format!("{k} ({n})"));
    let (mut waits, mut most) = (String::new(), String::new());
    if !on.is_empty() {
        waits = format!("; {} cannot start ({on})", stuck.len());
    }
    if !asks.is_empty() {
        most = format!("; asks holding the most: {asks}");
    }
    Ok(format!(
        "RED dry: dispatch has more room than work\nreason: room for {}, work for {}{waits}{most}\n",
        json::num(free),
        json::num(work)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::path::Path;

    const T0: i64 = 1_797_600_000;

    /// A read at `now` of items that take `units` and of `free` units, over one ready row, five on Tasks or in
    /// Waiting that cannot start, and two of a project that is off.
    fn inputs(dir: &Path, now: i64, units: u32, free: u32) -> Inputs<'_> {
        let ts = fleet_base::clock::utc_iso(now);
        let row = |key: &str, st: &str, group: &str, reason: &str, on: &str| {
            format!(
                r#"{{"project":"p","key":"{key}"{st},"group":"{group}","reason":"{reason}","on":"{on}"}}"#
            )
        };
        let rows = [
            row("p-3", r#","state":"ready""#, "next", "", ""),
            row("p-4", r#","state":"started""#, "started", "", ""),
            row(
                "p-5",
                r#","state":"waits""#,
                "scheduled",
                "date",
                "2027-01-11/0900",
            ),
            row(
                "p-6",
                r#","state":"human""#,
                "planned",
                "ask",
                "bbbbbb, aaaaaa",
            ),
            row("p-7", r#","state":"human""#, "off", "off", ""),
        ];
        let waiting = [
            row("p-8", "", "planned", "row", "p-1"),
            row("p-9", "", "planned", "row", "p-8"),
            row("p-1", "", "planned", "ask", "bbbbbb"),
            row("p-0", "", "off", "off", ""),
        ];
        let (rows, waiting) = (rows.join(","), waiting.join(","));
        Inputs {
            dir,
            now,
            gap: 6600,
            state: json::parse(&format!(r#"{{"rows":[{rows}],"waiting":[{waiting}]}}"#)),
            room: json::parse(&format!(
                r#"{{"ts":"{ts}","runnable":1,"units":{units},"free":{free}}}"#
            )),
            candidates: vec![],
        }
    }

    /// The reading after an hourly count of each `(units, free)`, the last at `T0`.
    fn after(s: &Scratch, hourly: &[(u32, u32)]) -> String {
        let n = hourly.len() as i64;
        let mut last = String::new();
        for (k, (units, free)) in hourly.iter().enumerate() {
            let now = T0 - (n - 1 - k as i64) * 3600;
            last = chain_line(&inputs(&s.0, now, *units, *free), false, 5).unwrap();
        }
        last
    }

    #[test]
    fn the_night_of_2026_12_31_trips_by_two_and_the_busy_afternoon_before_it_does_not() {
        let s = Scratch::new("dry-night");
        // room.jsonl's last read of each hour, 15:00 to 21:00
        let busy = [
            (74, 8),
            (187, 7),
            (182, 9),
            (180, 0),
            (175, 7),
            (94, 4),
            (114, 2),
        ];
        assert_eq!(after(&s, &busy), "dry_room_h=0\n");
        assert_eq!(reds(&inputs(&s.0, T0, 114, 2), false, 0.0).unwrap(), "");
        let s = Scratch::new("dry-night-2");
        // 22:00 to 02:00
        let night = [(22, 4), (4, 18), (4, 2), (5, 18), (5, 19)];
        assert_eq!(
            after(&s, &night),
            "dry_room_h=1\n",
            "a read with work enough starts it over"
        );
        let s = Scratch::new("dry-night-3");
        assert_eq!(
            after(&s, &[(4, 18), (5, 18), (5, 19), (6, 20)]),
            "dry_room_h=3\n"
        );
        assert_eq!(
            reds(&inputs(&s.0, T0, 6, 20), false, 2.0).unwrap(),
            "RED dry: dispatch has more room than work\n\
             reason: room for 20, work for 7; 5 cannot start (2 waiting on another row, \
             2 waiting on your answer, 1 waiting for a set date); asks holding the most: bbbbbb (4), aaaaaa (1)\n"
        );
        assert_eq!(reds(&inputs(&s.0, T0, 6, 20), false, 3.0).unwrap(), "");
    }

    #[test]
    fn work_enough_for_the_room_is_not_dry_and_one_short_is() {
        let s = Scratch::new("dry-edge");
        let dry = |units, free| {
            let (free, work) = room_and_work(&inputs(&s.0, T0, units, free)).unwrap();
            free > work
        };
        // the ready row not queued yet is work too
        assert!(!dry(4, 5));
        assert!(dry(4, 6));
        assert!(!dry(0, 0));
        // six heavy items fill ten units: it is their units that count, not the one item the read names
        assert!(!dry(12, 10));
    }

    #[test]
    fn a_hold_on_dispatch_is_never_dry_and_starts_the_hours_over() {
        let s = Scratch::new("dry-held");
        assert_eq!(after(&s, &[(0, 20), (0, 20), (0, 20)]), "dry_room_h=2\n");
        let now = inputs(&s.0, T0, 0, 20);
        assert_eq!(reds(&now, true, 0.0).unwrap(), "");
        assert_eq!(chain_line(&now, true, 5).unwrap(), "dry_room_h=0\n");
        assert_eq!(chain_line(&now, false, 5).unwrap(), "dry_room_h=0\n");
    }

    #[test]
    fn a_source_that_cannot_be_read_is_unknown() {
        let s = Scratch::new("dry-unknown");
        let unread = |i: Inputs| {
            assert_eq!(chain_line(&i, false, 5).unwrap(), "dry_room_h=?\n");
            assert_eq!(reds(&i, false, 0.0).unwrap(), "");
        };
        let now = || inputs(&s.0, T0, 0, 20);
        unread(Inputs {
            state: None,
            ..now()
        });
        unread(Inputs {
            room: None,
            ..now()
        });
        // a room line older than the gap says nothing of the room now
        unread(Inputs {
            now: T0 + 6600,
            ..now()
        });
    }
}
