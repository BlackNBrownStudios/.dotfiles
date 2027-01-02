//! ready_unstarted_h: how long the oldest row dispatch reads as ready (row-state `ready`) has sat
//! unstarted while dispatch had room to start one. It names no gate: any gate, hold or
//! cap that keeps a ready row from starting while there is room shows up by its effect.
//! The sightings are the orphan count's (orphans.rs), in `DIR/chain.ready.tsv`.

use crate::bench::orphans::{self, Sight};
use fleet_base::clock::epoch;
use fleet_base::json::{self, Value};
use std::fs;
use std::path::Path;

/// What one count reads. `None` is a source that could not be read.
pub struct Inputs<'a> {
    pub dir: &'a Path,
    pub now: i64,
    /// a room line or sightings file this long before `now` is stale (CHAIN_ORPHAN_GAP_S)
    pub gap: i64,
    /// fleet-dispatch's row-state.json, its last pass's state for each board row
    pub state: Option<Value>,
    /// the newest read of room.jsonl (last_room), the last pass's room
    pub room: Option<Value>,
    /// candidates.jsonl, each row's reasons the last pass skipped it
    pub candidates: Vec<Value>,
}

/// The newest room.jsonl line that read the room: its `free` is a number. A read the round's own launches
/// emptied carries a null `free` (pass_lines.rs room_line) and is skipped, so it neither ages a row nor starts the
/// sightings over. Newest is by `ts`, the later line on a tie: a round's own line is written once its launches
/// settle, after the lines of the kick serves read beside them (fleet-dispatch kick_serve, ar-12677), so the scan
/// from the end stops at the first read older than the newest so far. `None` when the file cannot be read or its
/// newest non-blank line is no object.
pub fn last_room(p: &Path) -> Option<Value> {
    let text = fs::read_to_string(p).ok()?;
    let mut lines = text.lines().rev().filter(|l| !l.trim().is_empty());
    let obj = |l: &str| json::parse(l).filter(|v| matches!(v, Value::Obj(_)));
    let newest = obj(lines.next()?)?;
    let read = |v: &Value| v.at("free").as_f64().is_some();
    let ts = |v: &Value| v.at("ts").as_str().and_then(epoch);
    let mut reads = std::iter::once(newest)
        .chain(lines.filter_map(obj))
        .filter(read);
    let mut best = reads.next()?;
    for v in reads {
        if ts(&v) <= ts(&best) {
            break;
        }
        best = v;
    }
    Some(best)
}

/// Whether the file at `p` was last written less than `gap` seconds before `now`. Row-state
/// carries no time of its own, and a dispatch that stopped passing leaves its last rows standing.
pub fn written_within(p: &Path, now: i64, gap: i64) -> bool {
    let at = fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    at.is_some_and(|d| now - (d.as_secs() as i64) < gap)
}

/// The free run units of a room line written inside the gap, 0 when no account had room.
pub(super) fn room(i: &Inputs) -> Option<f64> {
    let r = i.room.as_ref()?;
    let at = r.at("ts").as_str().and_then(epoch)?;
    let free = r.at("free").as_f64()?;
    (i.now - at < i.gap).then_some(free)
}

/// The hours from `first` to `now`, cut to one decimal.
pub(super) fn hours(now: i64, first: f64) -> f64 {
    ((now as f64 - first) / 360.0).floor() / 10.0
}

/// The `project:key` of each ready row, or `None` when the row-state cannot be read.
pub(super) fn ready_rows(i: &Inputs) -> Option<Vec<String>> {
    let rows = i.state.as_ref()?.at("rows");
    if !matches!(rows, Value::Arr(_)) {
        return None;
    }
    let ready = rows
        .items()
        .iter()
        .filter(|r| r.at("state").as_str() == Some("ready"));
    Some(ready.map(dispatch_key).collect())
}

/// A board row's `project:key`, as row-state and candidates both name it.
fn dispatch_key(r: &Value) -> String {
    format!("{}:{}", r.at("project").text(), r.at("key").text())
}

/// Each ready row with the hours it has been ready with room free, oldest first; with `keep`
/// the sightings are rewritten (the count), else only read (the reds). With no room free nothing the
/// KPI counts holds a row, so the sightings start over.
fn aged(i: &Inputs, keep: Option<u64>) -> Result<Option<Vec<(String, f64)>>, String> {
    let Some(free) = room(i) else {
        return Ok(None);
    };
    let Some(rows) = ready_rows(i) else {
        return Ok(None);
    };
    let rows = if free > 0.0 { rows } else { Vec::new() };
    let s = Sight {
        dir: i.dir,
        name: "ready",
        now: i.now,
        gap: i.gap,
        grace: 0,
    };
    let mut out: Vec<(String, f64)> = orphans::seen(&s, &rows, keep)?
        .into_iter()
        .map(|(k, f)| (k, hours(i.now, f)))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(Some(out))
}

/// The ready_unstarted_h line: the oldest ready row's hours, 0 with none, `?` when a source could
/// not be read. It keeps the sightings, waiting `wait` seconds for their lock.
pub fn chain_line(i: &Inputs, wait: u64) -> Result<String, String> {
    Ok(match aged(i, Some(wait))? {
        None => "ready_unstarted_h=?\n".into(),
        Some(rows) => {
            let most = rows.first().map_or(0.0, |r| r.1);
            format!("ready_unstarted_h={}\n", json::num(most))
        }
    })
}

/// The reason the last pass gave for skipping the row: its first `blocked` reason in candidates.
fn reason(i: &Inputs, row: &str) -> String {
    let c = i.candidates.iter().find(|c| dispatch_key(c) == row);
    match c.map(|c| c.at("blocked").items().first().map(Value::text)) {
        None => "not in the last pass's candidates".into(),
        Some(None) => "eligible but ranked out (area, rank or share)".into(),
        Some(Some(why)) => why,
    }
}

/// `RED ready <project>:<key>: ready with room free, dispatch: <reason>` for each ready row past
/// `bound` hours, oldest first. The line keys a red (chain_verbs.rs check), so it holds no hours or counts.
pub fn reds(i: &Inputs, bound: f64) -> Result<String, String> {
    let Some(rows) = aged(i, None)? else {
        return Ok(String::new());
    };
    Ok(rows
        .iter()
        .filter(|r| r.1 > bound)
        .map(|(k, _)| {
            format!(
                "RED ready {k}: ready with room free, dispatch: {}\n",
                reason(i, k)
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const T0: i64 = 1_797_600_000;

    fn state(rows: &[(&str, &str)]) -> Option<Value> {
        let r: Vec<String> = rows
            .iter()
            .map(|(k, st)| format!(r#"{{"project":"p","key":"{k}","state":"{st}"}}"#))
            .collect();
        json::parse(&format!(r#"{{"rows":[{}]}}"#, r.join(",")))
    }

    fn room_at(at: i64, free: u32) -> Option<Value> {
        let ts = fleet_base::clock::utc_iso(at);
        json::parse(&format!(r#"{{"ts":"{ts}","free":{free}}}"#))
    }

    fn inputs(dir: &Path, now: i64, state: Option<Value>, room: Option<Value>) -> Inputs<'_> {
        let c = r#"{"project":"p","key":"r-1","blocked":["fleet-bench triage queues it"]}"#;
        let candidates = [c, r#"{"project":"p","key":"r-2","blocked":[]}"#];
        Inputs {
            dir,
            now,
            gap: 6600,
            state,
            room,
            candidates: candidates.iter().filter_map(|l| json::parse(l)).collect(),
        }
    }

    #[test]
    fn a_ready_row_with_room_free_ages_and_trips_past_the_bound() {
        let s = Scratch::new("ready-age");
        let st = || state(&[("r-1", "ready"), ("r-2", "ready"), ("r-3", "live")]);
        let first = inputs(&s.0, T0, st(), room_at(T0, 30));
        assert_eq!(chain_line(&first, 5).unwrap(), "ready_unstarted_h=0\n");
        let later = T0 + 5400;
        let next = inputs(&s.0, later, st(), room_at(later - 60, 30));
        assert_eq!(chain_line(&next, 5).unwrap(), "ready_unstarted_h=1.5\n");
        assert_eq!(
            reds(&next, 1.0).unwrap(),
            "RED ready p:r-1: ready with room free, dispatch: fleet-bench triage queues it\n\
             RED ready p:r-2: ready with room free, dispatch: eligible but ranked out (area, rank or share)\n"
        );
        assert_eq!(reds(&next, 2.0).unwrap(), "");
    }

    #[test]
    fn no_room_free_counts_none_and_starts_the_sightings_over() {
        let s = Scratch::new("ready-full");
        let st = || state(&[("r-1", "ready")]);
        chain_line(&inputs(&s.0, T0, st(), room_at(T0, 30)), 5).unwrap();
        let t1 = T0 + 3600;
        let full = inputs(&s.0, t1, st(), room_at(t1, 0));
        assert_eq!(chain_line(&full, 5).unwrap(), "ready_unstarted_h=0\n");
        assert_eq!(reds(&full, 0.0).unwrap(), "");
        let t2 = T0 + 7200;
        let back = inputs(&s.0, t2, st(), room_at(t2, 30));
        assert_eq!(chain_line(&back, 5).unwrap(), "ready_unstarted_h=0\n");
    }

    #[test]
    fn an_unreadable_or_stale_source_is_unknown() {
        let s = Scratch::new("ready-unknown");
        let st = || state(&[("r-1", "ready")]);
        let no_state = inputs(&s.0, T0, None, room_at(T0, 1));
        assert_eq!(chain_line(&no_state, 5).unwrap(), "ready_unstarted_h=?\n");
        let no_room = inputs(&s.0, T0, st(), None);
        assert_eq!(chain_line(&no_room, 5).unwrap(), "ready_unstarted_h=?\n");
        let stale = inputs(&s.0, T0, st(), room_at(T0 - 6600, 1));
        assert_eq!(chain_line(&stale, 5).unwrap(), "ready_unstarted_h=?\n");
        assert_eq!(reds(&stale, 0.0).unwrap(), "");
    }

    #[test]
    fn last_room_reads_the_newest_read_of_the_room() {
        let s = Scratch::new("ready-last");
        let f = s.0.join("room.jsonl");
        write(&f, "{\"live\":1,\"free\":0}\n{\"live\":2,\"free\":3}\n\n");
        assert_eq!(last_room(&f).unwrap().at("live").as_f64(), Some(2.0));
        // a read its launches emptied (free null) is no read of the room: the one before it stands
        write(&f, "{\"live\":1,\"free\":3}\n{\"live\":2,\"free\":null}\n");
        assert_eq!(last_room(&f).unwrap().at("live").as_f64(), Some(1.0));
        // NEGATIVE CONTROL: a read with no unit free is a read, so it is the one returned
        write(&f, "{\"live\":1,\"free\":3}\n{\"live\":2,\"free\":0}\n");
        assert_eq!(last_room(&f).unwrap().at("free").as_f64(), Some(0.0));
        // a round's line lands after the serve read beside its launches, and the serve's is the newer read
        write(
            &f,
            "{\"ts\":\"2026-12-30T17:00:00Z\",\"live\":1,\"free\":3}\n{\"ts\":\"2026-12-30T17:01:00Z\",\"live\":3,\"free\":1}\n{\"ts\":\"2026-12-30T17:00:30Z\",\"live\":2,\"free\":2}\n",
        );
        assert_eq!(last_room(&f).unwrap().at("live").as_f64(), Some(3.0));
        // NEGATIVE CONTROL: in order, the last line is the newest
        write(
            &f,
            "{\"ts\":\"2026-12-30T17:00:00Z\",\"live\":1,\"free\":3}\n{\"ts\":\"2026-12-30T17:00:30Z\",\"live\":2,\"free\":2}\n",
        );
        assert_eq!(last_room(&f).unwrap().at("live").as_f64(), Some(2.0));
        write(&f, "{\"live\":1,\"free\":1}\nnot json\n");
        assert!(last_room(&f).is_none());
        assert!(last_room(&s.0.join("none")).is_none());
    }

    #[test]
    fn written_within_reads_the_file_time_against_now() {
        let s = Scratch::new("ready-written");
        let f = s.0.join("row-state.json");
        write(&f, "{}");
        let now = agent_core::now();
        assert!(written_within(&f, now, 6600));
        assert!(!written_within(&f, now + 6600, 6600));
        assert!(!written_within(&s.0.join("none"), now, 6600));
    }
}
