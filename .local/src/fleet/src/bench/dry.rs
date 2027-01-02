//! dry_room_h: how long dispatch has had more free run units than work to fill them, and what the rows that
//! cannot start wait on. queue-starved and ready_unstarted_h read work that does not start; with no work both
//! read healthy: from 23:00 on 2026-12-31 the fleet had 15 to 23 units free and 2 to 6 items to run for 20
//! hours, and nothing paged (ar-13498). The sources are ready.rs's, and the sightings `DIR/chain.dry.tsv`.

use crate::bench::orphans::{self, Sight};
use crate::bench::ready::{hours, ready_rows, room, Inputs};
use agent_core::board_count::{ASK, DEAD_GATE};
use fleet_base::json::{self, Value};

/// How many asks the line names, the ones most rows wait on first.
// mechanism: what fits on a page beside the counts.
const ASKS_NAMED: usize = 3;

/// Whether the last room read had more units free than there is work: its `runnable` queue items and the
/// ready rows not queued yet. None when a source could not be read.
fn dry(i: &Inputs) -> Option<bool> {
    let free = room(i)?;
    let runnable = i.room.as_ref()?.at("runnable").as_f64()?;
    Some(free > runnable + ready_rows(i)?.len() as f64)
}

/// The hours the room has been dry, 0 when it is not or while `held` (someone stopped dispatch on purpose);
/// `keep` as orphans::seen takes it.
fn age(i: &Inputs, held: bool, keep: Option<u64>) -> Result<Option<f64>, String> {
    let Some(dry) = dry(i) else {
        return Ok(None);
    };
    let rows: Vec<String> = (dry && !held).then(|| "dry".into()).into_iter().collect();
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
    let h = age(i, held, Some(wait))?.map_or("?".into(), json::num);
    Ok(format!("dry_room_h={h}\n"))
}

/// What a row that cannot start waits on, in the reader's words, from its row-state `reason`.
fn waits_on(row: &Value) -> &'static str {
    match row.at("reason").as_str().unwrap_or_default() {
        _ if row.at("state").as_str() == Some("human") => "you",
        ASK | DEAD_GATE | "secret" | "held" => "you",
        "date" => "a date",
        "row" => "another task",
        "file" => "a file another task is changing",
        "area" => "a task ahead of it in its area",
        "pr" => "a PR",
        _ => "something else",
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
    if age(i, held, None)?.is_none_or(|h| h <= bound) {
        return Ok(String::new());
    }
    let (Some(free), Some(ready), Some(state), Some(last)) =
        (room(i), ready_rows(i), i.state.as_ref(), i.room.as_ref())
    else {
        return Ok(String::new());
    };
    let work = last.at("runnable").as_f64().unwrap_or(0.0) + ready.len() as f64;
    let stuck: Vec<&Value> = state
        .at("rows")
        .items()
        .iter()
        .filter(|r| matches!(r.at("state").as_str(), Some("waits" | "human")))
        .collect();
    let on = tally(stuck.iter().map(|r| waits_on(r).to_string()));
    let on: Vec<String> = on.iter().map(|(k, n)| format!("{n} on {k}")).collect();
    let asks = tally(
        stuck
            .iter()
            .filter(|r| r.at("reason").as_str() == Some(ASK))
            .flat_map(|r| r.at("on").as_str().unwrap_or_default().split(", "))
            .filter(|a| !a.is_empty())
            .map(str::to_string),
    );
    let asks: Vec<String> = asks
        .iter()
        .take(ASKS_NAMED)
        .map(|(a, n)| format!("{a} ({n})"))
        .collect();
    let (mut waits, mut most) = (String::new(), String::new());
    if !on.is_empty() {
        waits = format!("; {} wait: {}", stuck.len(), on.join(", "));
    }
    if !asks.is_empty() {
        most = format!("; asks holding the most: {}", asks.join(", "));
    }
    Ok(format!(
        "RED dry: dispatch has more room than work\nreason: room for {} more, {} able to start{waits}{most}\n",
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

    /// A read at `now` of `runnable` items and `free` units, over one ready row and five that wait.
    fn inputs(dir: &Path, now: i64, runnable: u32, free: u32) -> Inputs<'_> {
        let ts = fleet_base::clock::utc_iso(now);
        let row = |st: &str, reason: &str, on: &str| {
            format!(r#"{{"project":"p","key":"k","state":"{st}","reason":"{reason}","on":"{on}"}}"#)
        };
        let rows = [
            row("ready", "", ""),
            row("started", "", ""),
            row("waits", "date", "2027-01-11/0900"),
            row("waits", "date", "2027-01-12/0900"),
            row("waits", "row", "p-1"),
            row("human", "ask", "bbbbbb, aaaaaa"),
            row("human", "ask", "bbbbbb"),
        ];
        Inputs {
            dir,
            now,
            gap: 6600,
            state: json::parse(&format!(r#"{{"rows":[{}]}}"#, rows.join(","))),
            room: json::parse(&format!(
                r#"{{"ts":"{ts}","runnable":{runnable},"free":{free}}}"#
            )),
            candidates: vec![],
        }
    }

    /// The reading after an hourly count of each `(runnable, free)`, the last at `T0`.
    fn after(s: &Scratch, hourly: &[(u32, u32)]) -> String {
        let n = hourly.len() as i64;
        let mut last = String::new();
        for (k, (runnable, free)) in hourly.iter().enumerate() {
            let now = T0 - (n - 1 - k as i64) * 3600;
            last = chain_line(&inputs(&s.0, now, *runnable, *free), false, 5).unwrap();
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
             reason: room for 20 more, 7 able to start; 5 wait: 2 on a date, 2 on you, 1 on another task; \
             asks holding the most: bbbbbb (2), aaaaaa (1)\n"
        );
        assert_eq!(reds(&inputs(&s.0, T0, 6, 20), false, 3.0).unwrap(), "");
    }

    #[test]
    fn work_enough_for_the_room_is_not_dry_and_one_short_is() {
        let s = Scratch::new("dry-edge");
        // the ready row not queued yet is work too
        assert_eq!(dry(&inputs(&s.0, T0, 4, 5)), Some(false));
        assert_eq!(dry(&inputs(&s.0, T0, 4, 6)), Some(true));
        assert_eq!(dry(&inputs(&s.0, T0, 0, 0)), Some(false));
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
