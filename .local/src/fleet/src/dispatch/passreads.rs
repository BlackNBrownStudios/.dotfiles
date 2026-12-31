//! The P238b part of lib/pass.sh's cmd_run (P295, branch `port/dispatch-switch`): the reads a pass makes before its
//! starts. Its room (pass_room, room_record, room_pick_back) over the probe of the fleet (probe_hosts, workers_free,
//! place_routed), its one read of the queue (pass_queue, head_skip) and the snapshots and records it writes from
//! them (hosts_probe_write, candidates_write, row_state_write, routed_record). pass.rs re-exports each.

use super::pass::room_flush;
use super::switch::Pass;
use std::time::Instant;

/// The timer of pass_room's parts (room_part): each part and its seconds since the last, to one decimal, said in
/// the room step (room_said), since the step was 14 s at p50 and nothing said which read took them (ar-10364).
struct Parts {
    t0: Instant,
    said: String,
}

impl Parts {
    fn new() -> Parts {
        Parts {
            t0: Instant::now(),
            said: String::new(),
        }
    }

    fn mark(&mut self, part: &str) {
        let now = Instant::now();
        let micros = now.duration_since(self.t0).as_micros();
        part_said(&mut self.said, part, micros);
        self.t0 = now;
    }
}

/// `<part> <s>.<tenths>s`, `; `-joined onto `said`.
fn part_said(said: &mut String, part: &str, micros: u128) {
    if !said.is_empty() {
        said.push_str("; ");
    }
    said.push_str(&format!(
        "{part} {}.{}s",
        micros / 1_000_000,
        micros / 100_000 % 10
    ));
}

/// lib/pass.sh:178 `pass_room`; called by P237 (kick_serve, kick_start, pass_wake_room) and cmd_run: `(room, live)`,
/// the starts that fit now (less the launching picks, `Pace::launching_n`) and this machine's run units held. Every
/// count in it shares one queue read (ACTIVE_SNAP) and one answer per worker session (SESSION_SNAP), its own for
/// the read and put back after, so no start reads them (ar-7539).
pub fn pass_room(pass: &mut Pass) -> Result<(i64, i64), String> {
    let active = pass.pace.active_snap.take();
    let sessions = std::mem::take(&mut pass.session_snap);
    let read = room_read(pass);
    pass.pace.active_snap = active;
    pass.session_snap = sessions;
    read
}

fn room_read(pass: &mut Pass) -> Result<(i64, i64), String> {
    let mut parts = Parts::new();
    match super::kickpace::active_items(pass) {
        Ok(snap) => {
            parts.mark("active_items");
            pass.session_snap = super::kickpace::room_sessions(pass, &snap)
                .iter()
                .filter_map(|l| super::reaploop::snap_line(l))
                .collect();
            pass.pace.active_snap = Some(snap);
            parts.mark("room_sessions");
        }
        Err(e) => {
            eprintln!("{e}");
            parts.mark("active_items");
        }
    }
    let runs = super::kickpace::live_runs(pass)?;
    parts.mark("live_runs");
    let live = super::pace::units_on(&runs, "");
    probe_hosts(pass)?;
    parts.mark("probe_hosts");
    let own = pass
        .host_room
        .get(&pass.fleet_host)
        .cloned()
        .unwrap_or_default();
    super::kickpace::own_room(pass, &own)?;
    parts.mark("own_room");
    // Room is this machine's units plus every placed worker's that takes a session now (workers_free).
    let remote = workers_free(pass)?.trim().parse::<i64>().unwrap_or(0);
    parts.mark("workers_free");
    let took = pass.pace.units_free.max(0) + remote;
    // A kick's serve beside its round's launches: a launch still running is in no read yet, so it comes off the
    // room whole, and a read whose room they took whole is no read of the room (room_record, ar-9918).
    let launching = pass.pace.launching_n;
    let room = (took - launching).max(0);
    let snap = pass.pace.active_snap.clone().unwrap_or_default();
    if !pass.dry && !snap.is_empty() && !pass.pace.total_live.is_empty() {
        room_record(pass, &snap, room, if launching > 0 { took } else { 0 })?;
        parts.mark("room_record");
    }
    pass.run.room_parts = parts.said;
    Ok((room, live))
}

/// lib/pass.sh:59 `room_record` <active> <room> <before>: the room read waiting on its picks (room_line, flushed by
/// room_flush): the runnable items, what fits, the live total, the accounts' room and the wake. A kick reads kblab
/// acct's room once for its room reads, kept in a file (kick_cache). A read beside launches (`before` not 0) has
/// no pick yet (room_flush), and room_pick_back's floor is what this sets.
fn room_record(pass: &mut Pass, active: &str, room: i64, before: i64) -> Result<i32, String> {
    room_flush(pass, 0)?;
    // The bash's locals: the place's queue and the accounts' read are this read's, put back after.
    let queue = std::mem::replace(&mut pass.place.queue, active.to_string());
    let p = &mut pass.pace;
    let acct = (
        std::mem::take(&mut p.acct_rows),
        std::mem::take(&mut p.acct_dir),
        std::mem::take(&mut p.acct_why),
        std::mem::replace(&mut p.acct_past_pace, false),
        std::mem::replace(&mut pass.round.acct_rc, 0),
    );
    let read = room_fits(pass, room, before);
    pass.place.queue = queue;
    let p = &mut pass.pace;
    (p.acct_rows, p.acct_dir, p.acct_why, p.acct_past_pace) = (acct.0, acct.1, acct.2, acct.3);
    pass.round.acct_rc = acct.4;
    read
}

fn room_fits(pass: &mut Pass, room: i64, before: i64) -> Result<i32, String> {
    let kept = super::kickpace::kick_cache(pass, "acct-room");
    let kept_text = if kept.is_empty() {
        String::new()
    } else {
        std::fs::read_to_string(&kept).unwrap_or_default()
    };
    if !kept_text.is_empty() {
        pass.pace.acct_rows = kept_text.clone();
    }
    // Once for every item's route, as unplaced reads it.
    if room != 0 || before != 0 {
        let rc = super::kickpace::acct_room(pass);
        pass.round.acct_rc = rc;
    }
    let free = if pass.round.acct_rc == 0 { room } else { 0 };
    if !kept.is_empty() && !pass.pace.acct_rows.is_empty() && kept_text.is_empty() {
        let _ = std::fs::write(&kept, &pass.pace.acct_rows);
    }
    let (room_s, before_s) = (room.to_string(), before.to_string());
    let fits = place_routed(
        pass,
        &["room-fits", "--room", &room_s, "--before", &before_s],
    )
    .unwrap_or_default();
    let (fits, runnable) = fits_words(&fits);
    let r = &mut pass.run;
    if !runnable.is_empty() {
        r.room_picks = "0".into();
        r.room_held.clear();
        let wake = r.kick_wake.split(' ').next().unwrap_or("");
        r.room_line = format!(
            "{} {runnable} {fits} {} {free} {wake}",
            crate::clock::now(),
            pass.pace.total_live
        );
    }
    if before != 0 {
        r.room_picks.clear();
    }
    r.room_base = Some(r.room_picks.clone());
    Ok(0)
}

/// `read -r fits runnable`: the first word of room-fits' first line and the rest of it.
fn fits_words(text: &str) -> (&str, &str) {
    let line = text.lines().next().unwrap_or("").trim_start();
    match line.split_once(char::is_whitespace) {
        Some((fits, rest)) => (fits, rest.trim()),
        None => (line, ""),
    }
}

/// lib/pass.sh:78 `room_pick_back`; called by P237 (round_slot_hold, start_round_one): a pick round_picks counted
/// in room_picks that a hold then kept from starting is no start the read owed, so it leaves the count, back to
/// room_base at the most (ar-12284).
pub fn room_pick_back(pass: &mut Pass) -> Result<i32, String> {
    let r = &mut pass.run;
    if let Some(back) = picks_back(&r.room_picks, r.room_base.as_deref()) {
        r.room_picks = back;
    }
    Ok(0)
}

/// room_pick_back over `picks` and `base`: the count less one, `base` (unset: 0) once that is none; None for no count.
fn picks_back(picks: &str, base: Option<&str>) -> Option<String> {
    let counted = !picks.starts_with('0') && picks.bytes().all(|b| b.is_ascii_digit());
    let n: i64 = picks.parse().ok().filter(|_| counted)?;
    Some(if n - 1 > 0 {
        (n - 1).to_string()
    } else {
        base.unwrap_or("0").to_string()
    })
}

/// lib/hosts.sh:231 `candidates_write`: `suggest --write`, the `suggest --json` lines in CANDIDATES for the hub's
/// Candidates fold, over the pass's gates and idle pools.
pub fn candidates_write(pass: &mut Pass) -> Result<i32, String> {
    super::switch::load_gates(pass)?;
    let today = super::restorepull::walk_env(pass)?;
    let routes = crate::env_set("TRIAGE_ROUTES").unwrap_or_default();
    let input = super::restorepull::frame(pass, "", true);
    let file = crate::env_set("CANDIDATES")
        .unwrap_or_else(|| format!("{}/candidates.jsonl", super::sys::state()));
    let r = super::restorepull::store(
        &["suggest", "--", "--write", &file],
        &input,
        &[("DISPATCH_TODAY", &today), ("TRIAGE_ROUTES", &routes)],
    );
    crate::call::put(&r.out);
    Ok(r.code)
}

/// lib/hosts.sh:239 `candidates_end_write`: the candidates snapshot again at a pass's end, only when its early write
/// did not land (none, or one older than this pass) or the judge wrote verdicts since. The boards read again (26 s on
/// 170 rows, 2026-12-10) only then.
pub fn candidates_end_write(pass: &mut Pass) -> Result<i32, String> {
    let file = crate::env_set("CANDIDATES")
        .unwrap_or_else(|| format!("{}/candidates.jsonl", super::sys::state()));
    let mtime = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let snap = mtime(std::path::Path::new(&file));
    let verdicts = mtime(&crate::dispatch_conf::verdicts_file());
    if !candidates_due(
        snap,
        verdicts,
        std::time::SystemTime::now(),
        pass.run.secs(),
    ) {
        return Ok(0);
    }
    candidates_write(pass)
}

/// The end write is due with no snapshot, one older than the pass's `secs`, or verdicts written since it.
fn candidates_due(
    snap: Option<std::time::SystemTime>,
    verdicts: Option<std::time::SystemTime>,
    now: std::time::SystemTime,
    secs: u64,
) -> bool {
    let Some(at) = snap else { return true };
    let age = now.duration_since(at).map_or(0, |d| d.as_secs());
    verdicts.is_some_and(|v| v > at) || age > secs
}

/// lib/hosts.sh:181 `hosts_end_write`: the hosts snapshot at a pass's end, on the starts' slots taken. Left when a
/// kick beside the pass wrote since (the snapshot's mtime is not the one hosts_probe_write kept), as its probe is
/// newer (ar-8793); a pass whose probe write did not land writes it whole.
pub fn hosts_end_write(pass: &mut Pass) -> Result<i32, String> {
    let snap = crate::env_set("HOSTS_SNAP")
        .unwrap_or_else(|| format!("{}/hosts.json", super::sys::state()));
    let at_file = format!("{snap}.pass");
    let at = std::fs::read_to_string(&at_file).unwrap_or_default();
    let _ = std::fs::remove_file(&at_file);
    let now = std::fs::metadata(&snap)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| format!("{}.{:09}", d.as_secs(), d.subsec_nanos()));
    match hosts_end_mode(at.trim(), now.as_deref()) {
        Some(mode) => super::kickhosts::hosts_write(pass, mode),
        None => Ok(0),
    }
}

/// The hosts end write's flags: whole ("") with no probe mark `at`, `--kick` (the probe's rates) on a snapshot
/// still at that mark, none when a kick wrote since (`now` differs).
fn hosts_end_mode(at: &str, now: Option<&str>) -> Option<&'static str> {
    if at.is_empty() {
        Some("")
    } else if now == Some(at) {
        Some("--kick")
    } else {
        None
    }
}

/// lib/core.sh:107 `head_skip` <gate> [queue]: the head of the runnable queue marked held on `gate` (item_skip).
/// rc 1 is the unreadable queue alone: a stamp item_skip could not write fails no pass (ar-10502).
pub fn head_skip(pass: &mut Pass, gate: &str, q: &str) -> Result<i32, String> {
    let q = if q.is_empty() {
        if pass_queue(pass)? != 0 {
            eprintln!("head_skip: the queue's runnable items could not be read, so no item is marked held on {gate}");
            return Ok(1);
        }
        pass.run.next_queued.clone().unwrap_or_default()
    } else {
        q.to_string()
    };
    if let Some(head) = q.lines().next().filter(|l| !l.is_empty()) {
        let _ = super::kickcycle::item_skip(pass, head, gate, "", "");
    }
    Ok(0)
}

/// lib/hosts.sh:172 `hosts_probe_write`: the probe's hosts snapshot, the mtime it wrote kept in `HOSTS_SNAP.pass`,
/// which the pass's end write compares (hosts_end_write).
pub fn hosts_probe_write(pass: &mut Pass) -> Result<i32, String> {
    let snap = crate::env_set("HOSTS_SNAP")
        .unwrap_or_else(|| format!("{}/hosts.json", super::sys::state()));
    let at = format!("{snap}.pass");
    let _ = std::fs::remove_file(&at);
    if super::kickhosts::hosts_write(pass, "")? != 0 {
        return Ok(1);
    }
    let Some(mtime) = std::fs::metadata(&snap)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
    else {
        return Ok(1);
    };
    let stamp = format!("{}.{:09}\n", mtime.as_secs(), mtime.subsec_nanos());
    Ok(i32::from(std::fs::write(&at, stamp).is_err()))
}

/// lib/core.sh:240 `pass_queue`: the pass's one read of the runnable queue in `Run::next_queued`, one JSON object a
/// line, kept even when empty; rc 1 when it does not read.
pub fn pass_queue(pass: &mut Pass) -> Result<i32, String> {
    if pass.run.next_queued.is_some() {
        return Ok(0);
    }
    match super::kickcycle::runnable(pass, true) {
        Ok(items) => {
            let lines: Vec<String> = items.iter().map(crate::json::Value::to_json).collect();
            pass.run.next_queued = Some(lines.join("\n"));
            Ok(0)
        }
        Err(_) => Ok(1),
    }
}

/// lib/hosts.sh:28 `place_routed` <op> [args]: place_store for an op that routes the item to know which harness a
/// worker must run (route.rs host_agent): the trainee lane and the gateway are read first.
pub fn place_routed(pass: &mut Pass, rest: &[&str]) -> Result<String, String> {
    super::kickcycle::trainee_load(pass)?;
    super::kickpace::load_gateway_down(pass)?;
    super::kickcycle::place_store(pass, rest)
}

/// lib/hosts.sh:43 `probe_hosts`: the HOST_* maps from one probe of each placed worker and, on the lease holder, of
/// this machine, with each one's room (probe.rs). A kick's later rounds keep each worker's kit and harnesses and
/// the first round's booked read. The forge bot's grants are read beside the ssh, and the trainee lane and gateway
/// state every item's route reads are read here once (ar-8959).
pub fn probe_hosts(pass: &mut Pass) -> Result<i32, String> {
    let pl = &mut pass.place;
    if !pass.run.kick {
        pl.harn.clear();
        pl.harn_why.clear();
        pl.kit.clear();
        pl.booked.clear();
    }
    pl.probe.clear();
    pl.missing.clear();
    pl.mem.clear();
    pass.host_taken.clear();
    pass.host_room.clear();
    let grants = std::thread::spawn(|| {
        let me = super::sys::own_tool();
        crate::ask::sys::run(
            &[me.as_str(), "store", "bot-grants"],
            &crate::ask::sys::Opt::default(),
        );
    });
    super::kickcycle::trainee_load(pass)?;
    super::kickpace::load_gateway_down(pass)?;
    match super::kickcycle::place_store(pass, &["probe-table"]) {
        Ok(table) => probe_fill(pass, &super::place::maps(&table)),
        Err(e) => eprintln!("{e}"),
    }
    let _ = grants.join();
    Ok(0)
}

/// The probe's table read back into the pass's maps, as probe_hosts' `PLACE_MAPS` loop did.
fn probe_fill(
    pass: &mut Pass,
    maps: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
) {
    for (map, rows) in maps {
        for (name, value) in rows {
            let pl = &mut pass.place;
            let into = match map.as_str() {
                "var" => {
                    pl.booked = value.clone();
                    continue;
                }
                "room" => {
                    pass.host_room.insert(name.clone(), value.clone());
                    continue;
                }
                "taken" => {
                    pass.host_taken
                        .insert(name.clone(), value.trim().parse().unwrap_or(0));
                    continue;
                }
                "probe" => &mut pl.probe,
                "kit" => &mut pl.kit,
                "harn" => &mut pl.harn,
                "harn_why" => &mut pl.harn_why,
                "missing" => &mut pl.missing,
                "mem" => &mut pl.mem,
                "slot_full" => &mut pl.slot_full,
                _ => continue,
            };
            into.insert(name.clone(), value.clone());
        }
    }
}

/// lib/row-facts.sh:15 `row_state_write` [--no-record]: the pass's row-state record in ROW_STATE, the skipped
/// events of its changes and, without --no-record, its KPI line (rowstate.rs). rc 1 when it is unreadable or not
/// written, said and counted in ROW_STATE_FAIL.
pub fn row_state_write(pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    let mut args = vec!["row-state-write", "--"];
    args.extend_from_slice(rest);
    row_state_read(pass, &args)
}

/// lib/row-facts.sh:18 `routed_record`: the KPI line of a pass that routed (exits_pass), read after its route-rows.
pub fn routed_record(pass: &mut Pass) -> Result<i32, String> {
    row_state_read(pass, &["routed-record"])
}

/// lib/row-facts.sh:7 `row_state_read` <op> [words]: a row-state op over the pass's gates and the idle pools it
/// (walk_frame, read once a pass), the gates loaded once a pass.
fn row_state_read(pass: &mut Pass, args: &[&str]) -> Result<i32, String> {
    super::switch::load_gates(pass)?;
    let today = super::restorepull::walk_env(pass)?;
    let routes = crate::env_set("TRIAGE_ROUTES").unwrap_or_default();
    // walk_frame '': the idle pools read now when no step before read them (a dry or BLOCKED pass).
    let input = super::restorepull::frame(pass, "", true);
    let mut env = vec![
        ("DISPATCH_TODAY", today.as_str()),
        ("TRIAGE_ROUTES", routes.as_str()),
    ];
    env.extend(pass.row_env.pairs());
    let r = super::restorepull::store(args, &input, &env);
    crate::call::put(&r.out);
    Ok(r.code)
}

/// lib/hosts.sh:69 `workers_free`: the run units free on every placed worker that takes a session now (place.rs
/// workers_free), the room a pass adds to this machine's own; 0 when it does not read.
pub fn workers_free(pass: &mut Pass) -> Result<String, String> {
    Ok(super::kickcycle::place_store(pass, &["workers-free"]).unwrap_or_else(|_| "0".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn a_pick_back_leaves_the_count_down_to_its_base() {
        assert_eq!(picks_back("3", Some("1")).as_deref(), Some("2"));
        assert_eq!(picks_back("1", Some("0")).as_deref(), Some("0"));
        assert_eq!(
            picks_back("1", None).as_deref(),
            Some("0"),
            "an unset base reads 0"
        );
        assert_eq!(
            picks_back("1", Some("")).as_deref(),
            Some(""),
            "a read beside launches keeps no count"
        );
        for none in ["", "0", "01", "x", "-1"] {
            assert_eq!(picks_back(none, Some("5")), None, "{none:?} is no count");
        }
    }

    #[test]
    fn room_fits_reads_its_first_word_and_the_rest() {
        assert_eq!(fits_words("2 ar-1 ar-2\nnext"), ("2", "ar-1 ar-2"));
        assert_eq!(fits_words("0"), ("0", ""));
        assert_eq!(fits_words(""), ("", ""));
    }

    #[test]
    fn room_parts_say_seconds_to_one_decimal() {
        let mut said = String::new();
        part_said(&mut said, "active_items", 850_000);
        part_said(&mut said, "probe_hosts", 12_345_678);
        assert_eq!(said, "active_items 0.8s; probe_hosts 12.3s");
    }

    #[test]
    fn the_probe_table_fills_the_maps_it_names() {
        let mut pass = Pass::default();
        pass.place.probe.insert("gone".into(), "x".into());
        let row = |k: &str, v: &str| BTreeMap::from([(k.to_string(), v.to_string())]);
        let maps = BTreeMap::from([
            ("probe".to_string(), row("razer", "ok")),
            ("room".to_string(), row("razer", "2 4")),
            ("taken".to_string(), row("razer", "1")),
            ("var".to_string(), row("booked", "b")),
            ("other".to_string(), row("razer", "z")),
        ]);
        probe_fill(&mut pass, &maps);
        assert_eq!(
            pass.place.probe.get("razer").map(String::as_str),
            Some("ok")
        );
        assert_eq!(pass.host_room.get("razer").map(String::as_str), Some("2 4"));
        assert_eq!(pass.host_taken.get("razer"), Some(&1));
        assert_eq!(pass.place.booked, "b");
    }

    #[test]
    fn the_candidates_end_write_runs_only_on_a_stale_or_judged_snapshot() {
        use std::time::{Duration, SystemTime};
        let now = SystemTime::now();
        let ago = |s: u64| Some(now - Duration::from_secs(s));
        assert!(
            !candidates_due(ago(10), ago(60), now, 30),
            "a quiet pass writes once"
        );
        assert!(
            candidates_due(ago(10), ago(5), now, 30),
            "a verdict since reads the board again"
        );
        // NEGATIVE CONTROLS: a snapshot older than the pass, none at all, no verdicts file
        assert!(candidates_due(ago(60), ago(90), now, 30));
        assert!(candidates_due(None, ago(5), now, 30));
        assert!(!candidates_due(ago(10), None, now, 30));
    }

    #[test]
    fn the_hosts_end_write_reuses_the_probe_rates_and_leaves_a_kick_snapshot() {
        assert_eq!(
            hosts_end_mode("12.000000001", Some("12.000000001")),
            Some("--kick")
        );
        assert_eq!(
            hosts_end_mode("12.000000001", Some("13.000000000")),
            None,
            "a kick wrote since"
        );
        // NEGATIVE CONTROLS: no probe mark writes it whole, snapshot or not
        assert_eq!(hosts_end_mode("", Some("12.000000001")), Some(""));
        assert_eq!(hosts_end_mode("", None), Some(""));
        assert_eq!(hosts_end_mode("12.000000001", None), None);
    }
}
