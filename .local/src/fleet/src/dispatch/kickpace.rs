//! lib/pace.sh in Rust, the P237a half of the P237 part (kickcycle.rs re-exports it): how many may start and
//! whose, from the live run units, the Claude accounts, the load and machine gates and the gateway.
//!
//! Each `pub fn` is the bash function of the same name over the pass (`Pass`, the pace globals in
//! `Pass::pace`), calling the store ops' own Rust, never `fleet-dispatch store`. Where the bash ran a read
//! in a `$(...)` subshell so its side effects were dropped (every `$(gate)`), the Rust puts that state back
//! (`gate` the account pick, `gate_with` the floor flag). A one-line wrapper of a store op with no pass state (units_on, record_read,
//! outside reads of `active-items`) has no twin here: its caller calls the op's function.
//! The hosts.sh helpers it calls (place_store, remote_open), the start of items (start_items) and item_skip
//! are the other P237 modules', through kickcycle.rs.

use super::kickcycle::{item_skip, place_store, remote_open, runnable_held, start_items};
use super::pace::{acct_pick, gate_id, has_tag, Pick};
use super::switch::{host_free, Pass};
use super::{active, feed, gate as gates, live, load, marks, snap, sys};
use crate::machine::Machine;
use fleet_base::call::{say, Call};
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// The rc of a floor start that started nothing: none of its items is queued, or a gate other than the
/// weekly pace holds it (the entry's FLOOR_SHUT).
pub const FLOOR_SHUT: i32 = 10; // mechanism: an exit code the floors and the entry agree on, no operator choice

/// lib/pace.sh's settings and pass state, the bash globals of the same names. The entry (P239) fills the
/// settings as fleet-dispatch's head sets them; the rest starts empty each pass or kick.
#[derive(Default)]
pub struct Pace {
    /// DISPATCH_RUN_TYPES and FLEET_STATE_FILE: the run-type profile file (its check's answer is
    /// `Pass::profiles`) and the fleet state document. PARKED_DIR, HARNESSES and SESSION_SNAP are `Pass`'s.
    pub run_types: String,
    pub state_file: String,
    /// MAX_LOAD, WAKE_SETTLE_MIN, DISPATCH_LOADAVG, DISPATCH_PROC_STAT, DISPATCH_CPUS_ALLOWED and
    /// DISPATCH_CPU_SAMPLES: what the load ops (load.rs) read.
    pub max_load: String,
    pub wake_settle_min: String,
    pub loadavg: String,
    pub proc_stat: String,
    pub cpus_allowed: String,
    pub cpu_samples: String,
    /// LEVEL, NOTES_INGEST, HEADROOM, DISPATCH_STARVED_MIN, LANE_CACHE and LANE_FALLBACK_TTL: the rest of
    /// what headroom_ran hands the headroom ops.
    pub level: String,
    pub notes_ingest: String,
    pub headroom: String,
    pub starved_min: String,
    pub lane_cache: String,
    pub lane_ttl: String,
    /// DISPATCH_ASK_FRESH_H and DISPATCH_CLUSTER_PROJECTS: how fresh an ask the human floor takes, and the
    /// projects whose work waits on the cluster (outside_mark).
    pub ask_fresh_h: String,
    pub cluster_projects: String,
    /// SCRATCH: the command's scratch dir, empty for none.
    pub scratch: String,
    /// ACTIVE_SNAP: a step's one read of the active items, None when it keeps none.
    pub active_snap: Option<String>,
    /// ACCT_ROWS and PICK_ACCT_ROWS: the `claude-acct room --json` answer a step, and the one the round's
    /// pick read; empty for none.
    pub acct_rows: String,
    pub pick_acct_rows: String,
    /// ACCT_DIR, ACCT_WHY and ACCT_PAST_PACE: acct_room's answer.
    pub acct_dir: String,
    pub acct_why: String,
    pub acct_past_pace: bool,
    /// SHORT_PASS and TRAINEE_GATE: the start is the short floor's, or a trainee's (gate reads neither the
    /// accounts nor this machine's load then). HUMAN_PASS, the human floor's, is `Run::human_pass`.
    pub short_pass: bool,
    pub trainee_gate: bool,
    /// TOTAL_LIVE, NEEDS_LIVE and WORKING_LIVE: live_total's counts, empty when unreadable.
    pub total_live: String,
    pub needs_live: String,
    pub working_live: String,
    /// UNITS_FREE: the run units this machine's own starts may take (own_room).
    pub units_free: i64,
    /// GATEWAY_READ, GATEWAY_DOWN and CLUSTER_WORDS: load_gateway_down's once-a-pass read.
    pub gateway_read: bool,
    pub gateway_down: String,
    pub cluster_words: String,
    /// PICK_SHARE: the reads of the round of picks open now (shared_read), None outside one.
    pub pick_share: Option<HashMap<String, Result<String, String>>>,
    /// START_PENDING and LAUNCHING_N: the picks of a round not launched yet, and a kick serve's launches
    /// still running. STARTED, this pass's starts, is `Run::started`.
    pub start_pending: i64,
    pub launching_n: i64,
    /// LAND_STARTED: this reap's land units, unit to its start.
    pub land_started: BTreeMap<String, String>,
    /// PLACE_ITEM: the item place_store's item ops read (workflow_scope_why).
    pub place_item: String,
}

/// A store op's flags as the bash passed them, for an op body that reads its settings off a `Call`.
fn call(op: &str, flags: Vec<(&str, String)>) -> Call {
    Call {
        op: op.to_owned(),
        words: vec![],
        flags: flags.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    }
}

/// A command's stdout less its trailing newlines, as `$(...)` reads it.
fn out(words: &[&str]) -> String {
    sys::read(words, None).out.trim_end_matches('\n').to_owned()
}

/// state_since -> the oldest generated_epoch a state document a pass reads may carry (`agent-core state stale-secs`).
pub fn state_since() -> i64 {
    let stale = crate::core_cli::state::stale_secs();
    fleet_base::clock::now() - agent_core::fleet_state::stale_or_all(stale)
}

/// live_store_flags -> the flags live-held reads besides --runner, with the sessions a pass asked already.
fn live_store_flags(pass: &Pass) -> Vec<(&'static str, String)> {
    let p = &pass.pace;
    let snap: String = pass
        .session_snap
        .iter()
        .map(|(k, v)| format!("{k} {v}\n"))
        .collect();
    let profiles = if pass.profiles.is_some() { "ok" } else { "" };
    vec![
        ("--parked", pass.parked_dir.display().to_string()),
        ("--profiles", profiles.to_owned()),
        ("--run-types", p.run_types.clone()),
        ("--harnesses", pass.harnesses.clone()),
        ("--file", p.state_file.clone()),
        ("--since", state_since().to_string()),
        ("--snap", snap),
    ]
}

/// active_items -> the active queue items, one JSON object a line: the step's kept read (ACTIVE_SNAP) when
/// it holds one, else the command's one read in SCRATCH until an item write (snap.rs). Err on a failed read.
pub fn active_items(pass: &Pass) -> Result<String, String> {
    if let Some(kept) = &pass.pace.active_snap {
        return Ok(kept.clone());
    }
    match snap::active(&pass.pace.scratch) {
        (0, text) => Ok(text),
        (rc, _) => Err(format!("agent-queue list --state active exited {rc}")),
    }
}

/// live_held <dispatch|other> -> "<project>/<area> <weight>[ <host>]" for each running queue item whose
/// session is alive and that holds units or load (live.rs). A read that fails says so and holds nothing,
/// as the bash's `return 0` did.
fn live_held(pass: &Pass, dispatch: bool) -> String {
    let items = active_items(pass).unwrap_or_default();
    let sessions = active::item_sessions(&json::values(&items), &pass.fleet_host).join("\n");
    let c = call("live-held", live_store_flags(pass));
    match live::live_lines(&c, dispatch, &sessions) {
        Ok(rows) => rows.join("\n"),
        Err(e) => {
            eprintln!("{e}");
            String::new()
        }
    }
}

/// live_runs -> the runs this runner started itself: what its run units are held by.
pub fn live_runs(pass: &mut Pass) -> Result<String, String> {
    Ok(live_held(pass, true))
}

/// weight_units <weight> -> the run units an item of that weight holds.
#[expect(
    dead_code,
    reason = "lib/pass.sh calls its bash twin until P239 ports the entry"
)]
pub(crate) fn weight_units(weight: &str) -> i64 {
    if weight == "heavy" {
        2
    } else {
        1
    }
}

/// `nproc` (with `--all`, every CPU) over the CPUs this process may run on, without the OMP_* limits a
/// build exports, which would shrink it below the set the CPU busy sums.
fn nproc(all: bool) -> String {
    let mut words = vec![
        "env",
        "-u",
        "OMP_NUM_THREADS",
        "-u",
        "OMP_THREAD_LIMIT",
        "nproc",
    ];
    if all {
        words.push("--all");
    }
    out(&words)
}

/// pace_cores -> the cores the load pace judges; 1 when nproc cannot say.
pub fn pace_cores() -> String {
    let n = nproc(false);
    if n.is_empty() {
        "1".into()
    } else {
        n
    }
}

/// headroom_ran <op> [args] -> a headroom op (headroom.rs) over the pass's machine table (place_ran) and this pass's
/// settings: the load ops', live-held's, the level and the snapshot; its rc 0 or 1 too (headroom-write: 1 wrote nothing).
pub(crate) fn headroom_ran(
    pass: &mut Pass,
    op: &str,
    rest: &[&str],
) -> Result<crate::kept::Ran, String> {
    let args = headroom_args(pass, op, rest);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    super::kickround::place_ran(pass, &args)
}

fn headroom_args(pass: &Pass, op: &str, rest: &[&str]) -> Vec<String> {
    let p = &pass.pace;
    let mut flags = vec![
        ("--cores", pace_cores()),
        ("--all-cpus", nproc(true)),
        ("--max", p.max_load.clone()),
        ("--settle-min", p.wake_settle_min.clone()),
        ("--fresh", "0".into()),
        ("--loadavg", p.loadavg.clone()),
        ("--proc-stat", p.proc_stat.clone()),
        ("--cpus", p.cpus_allowed.clone()),
        ("--samples", p.cpu_samples.clone()),
    ];
    flags.extend(live_store_flags(pass));
    flags.extend([
        ("--level", p.level.clone()),
        ("--scratch", p.scratch.clone()),
        ("--ingest", p.notes_ingest.clone()),
        ("--headroom", p.headroom.clone()),
        ("--starved-min", p.starved_min.clone()),
        ("--cache", p.lane_cache.clone()),
        ("--ttl", p.lane_ttl.clone()),
    ]);
    let mut args = vec![op.to_owned()];
    for (k, v) in flags {
        args.extend([k.to_owned(), v]);
    }
    args.extend(rest.iter().map(|w| (*w).to_owned()));
    args
}

/// holder_room -> this machine's row's room, "<slots> <young> <share %> <sessions> <why>" (place.rs own_room).
pub fn holder_room(pass: &mut Pass) -> Result<String, String> {
    place_store(pass, &["holder-room"])
}

/// fill_own_row [<holder room>] -- fill this machine's row's room in the table (HOST_ROOM), from holder_room
/// unless the caller read it (empty). Its one writer; a failed read leaves the row no room.
pub fn fill_own_row(pass: &mut Pass, room: &str) {
    let room = if room.is_empty() {
        holder_room(pass).unwrap_or_default()
    } else {
        room.to_owned()
    };
    pass.host_room.insert(pass.fleet_host.clone(), room);
}

/// own_room [<holder room>] -- UNITS_FREE, the run units this machine's own starts may take: what its
/// measured memory holds beside the live ones, which its row keeps (HOST_ROOM, HOST_TAKEN reset). A floor
/// starts on its own UNITS_FREE, never past its row's memory, which each start here takes from.
pub fn own_room(pass: &mut Pass, room: &str) -> Result<i32, String> {
    fill_own_row(pass, room);
    pass.host_taken.insert(pass.fleet_host.clone(), 0);
    pass.pace.units_free = host_free(pass, &pass.fleet_host);
    Ok(0)
}

/// live_counts -> the counts of the fleet state document ({live, needs, working, dispatch, stalled}), or
/// None when it is missing, unreadable or older than state_since.
pub fn live_counts(pass: &Pass) -> Option<Value> {
    let doc =
        crate::live_sessions::document(Path::new(&pass.pace.state_file), Some(state_since()))?;
    crate::live_sessions::counts(&doc)
}

/// A count as jq's `. // "" | tostring` writes it: nothing for null or false, a string as it is.
fn count_text(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::Str(s) => s.clone(),
        v => v.to_json(),
    }
}

/// live_total -- TOTAL_LIVE, the live Claude sessions, NEEDS_LIVE, those waiting on the human, and
/// WORKING_LIVE, from the fleet state document. TOTAL_LIVE is empty when that is unreadable, or when the
/// profile file fails its check, which reads every run as unwatched: the live runs cannot be counted then,
/// so nothing starts (cmd_run).
pub(crate) fn live_total(pass: &mut Pass) -> Result<i32, String> {
    // A profile file that fails its check (entry.rs reap_pass) reads every run as unwatched.
    let counts = if pass.profiles.is_some() {
        live_counts(pass).unwrap_or_default()
    } else {
        Value::Null
    };
    let p = &mut pass.pace;
    p.total_live = count_text(counts.at("live"));
    p.needs_live = count_text(counts.at("needs"));
    p.working_live = count_text(counts.at("working"));
    Ok(0)
}

/// item_headline <item> -> its title, else the first line of its task that is not blank, its indent cut.
pub fn item_headline(it: &Value) -> String {
    let title = it.str_at("title");
    if title.chars().any(|c| !c.is_whitespace()) {
        return title.to_owned();
    }
    it.str_at("task")
        .split('\n')
        .find(|l| l.chars().any(|c| !c.is_whitespace()))
        .map(|l| l.trim_start().to_owned())
        .unwrap_or_default()
}

/// held_mark -- each queued item runnable leaves out (runnable_held) gets a skipped event naming its gate:
/// files (another item holds a file it names, or an earlier queued one naming it goes first), live (a run of
/// its own is live) or merge-queue (its PR is in its merge queue, ar-11443); a client's project hidden here
/// gets pick's hidden event, by slug, so its headline and area stay off the chain log. item_skip writes one
/// an item a gate. Run after the pass; a failed runnable_held read names nothing and says so on stderr.
/// Why: those items never reached a pick, so nothing named them (ar-9880).
pub fn held_mark(pass: &mut Pass) -> Result<i32, String> {
    let Ok(held) = runnable_held(pass) else {
        eprintln!("held_mark: runnable_held failed, so no held item is named this pass");
        return Ok(0);
    };
    // A map that cannot be read hides nothing, as project_visible.
    let reg = project_map::Registry::from_path(&crate::map_path());
    let runner = crate::release_state::facts::quiet;
    let mut machine = Machine::new(std::env::var("PROJECT_MACHINE_PROFILE").ok(), &runner);
    for line in held.lines().take_while(|l| !l.is_empty()) {
        let Some(it) = json::parse(line) else {
            continue;
        };
        let raw = it.str_at("project");
        let project = crate::queue::additem::key_of(reg.as_ref(), raw);
        let skip =
            if !project.is_empty() && reg.as_ref().is_some_and(|r| !machine.sees(r, &project)) {
                item_skip(pass, line, "hidden", it.str_at("slug"), "")
            } else {
                let gate = it.at("held").str_at("gate");
                let by = it.at("held").str_at("by");
                let head = item_headline(&it);
                match gate {
                    "files" => {
                        let lock = it.at("held").str_at("lock");
                        item_skip(
                            pass,
                            line,
                            gate,
                            &format!("{head} (lock {lock} is held by {by})"),
                            "",
                        )
                    }
                    "live" | "merge-queue" => {
                        let said = it.at("held").str_at("say");
                        item_skip(pass, line, gate, &format!("{head} ({said})"), "")
                    }
                    _ => Ok(0),
                }
            };
        if let Err(e) = skip {
            eprintln!("held_mark: {e}");
        }
    }
    Ok(0)
}

/// outside_mark -- records on each queued item what holds it from outside dispatch's own wait (marks.rs),
/// and says what it could not write.
pub fn outside_mark(pass: &Pass) {
    for line in marks::outside_marks(&pass.pace.cluster_projects, &cluster_words()) {
        say("fleet-dispatch", &line);
    }
}

/// kick_cache <name> -> the path of a file a kick keeps its reads in (cmd_kick clears them), empty outside
/// a kick or with no scratch: its later rounds serve by it (ar-10364).
pub fn kick_cache(pass: &Pass, name: &str) -> String {
    if !pass.run.kick || pass.pace.scratch.is_empty() {
        return String::new();
    }
    format!("{}/kick-{name}", pass.pace.scratch)
}

/// room_sessions <active items> -> "<host>|<server>|<session> <rc>" for each worker session the items
/// name, rc session_live's answer (snap.rs). pass_room keeps them in SESSION_SNAP.
pub fn room_sessions(pass: &Pass, items: &str) -> Vec<String> {
    snap::room_lines(items, &pass.fleet_host, &kick_cache(pass, "live"))
}

/// human_urgent <item json lines> -> the human's own work among them, which their standing rule keeps clear
/// of the weekly pace (marks.rs): urgent, a fresh ask, or an approved plan's first phase not started this pass.
pub fn human_urgent(pass: &Pass, items: &str) -> Result<String, String> {
    let fresh_h: f64 = pass.pace.ask_fresh_h.parse().map_err(|_| {
        format!(
            "human_urgent: DISPATCH_ASK_FRESH_H {} is no number",
            pass.pace.ask_fresh_h
        )
    })?;
    let items = json::slurp(items, "items")?;
    let now = fleet_base::clock::now();
    let urgent = marks::human_urgent(
        &items,
        now,
        fresh_h,
        &pass.run.plans_started,
        crate::plans::superseded,
    )?;
    Ok(urgent
        .iter()
        .map(|i| i.to_json())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// sync_sprint_tags -- keep each queued board item's `sprint` tag in step with the board's open sprints
/// (marks.rs). A board that does not read changes nothing; a dry run writes nothing.
pub(crate) fn sync_sprint_tags(pass: &mut Pass) {
    if pass.dry {
        return;
    }
    let Some(board) = feed::feed_text() else {
        return;
    };
    for line in marks::sprint_changes(&board) {
        say("fleet-dispatch", &line);
        pass.run.next_queued = None;
    }
}

/// gate, with the floor `set` turns on, as the bash's `HUMAN_PASS=1 gate` in `$(...)`: the floor flag is
/// put back after (gate puts back the account state itself).
fn gate_with(pass: &mut Pass, set: fn(&mut Pass)) -> Result<String, String> {
    let kept = (
        pass.run.human_pass,
        pass.run.review_pass,
        pass.pace.short_pass,
    );
    set(pass);
    let why = gate(pass);
    (
        pass.run.human_pass,
        pass.run.review_pass,
        pass.pace.short_pass,
    ) = kept;
    why
}

/// review_floor_start <item json lines> <room> <why> -- start the validate items among them past the
/// dispatch stage's hold; the hold stands. A runners hold, a restore walk, account room, load and memory hold
/// them as any start. FLOOR_SHUT when <why> is no such hold, none is queued or another gate holds.
pub(crate) fn review_floor_start(
    pass: &mut Pass,
    items: &str,
    room: &str,
    why: &str,
) -> Result<i32, String> {
    if gate_id(why) != "hold" {
        return Ok(FLOOR_SHUT);
    }
    let reviews: Vec<Value> = json::values(items)
        .into_iter()
        .filter(|it| has_tag(it, "validate"))
        .collect();
    if reviews.is_empty() || !gate_with(pass, |p| p.run.review_pass = true)?.is_empty() {
        return Ok(FLOOR_SHUT);
    }
    say(
        "fleet-dispatch",
        &format!("{why}; the validate items start past the dispatch hold"),
    );
    let ordered = super::kickcycle::pass_order(pass, &reviews);
    pass.run.review_pass = true;
    let rc = start_items(pass, &ordered, room);
    pass.run.review_pass = false;
    rc
}

/// human_floor_start <item json lines> <room> <why> -- start the human's urgent items and fresh asks among
/// them past <why>, the gates that held the pass, once nothing but the weekly pace holds it; the hold
/// stands. Load, memory and fleet-assess hold them as any start. FLOOR_SHUT when none is queued or another
/// gate holds.
pub(crate) fn human_floor_start(
    pass: &mut Pass,
    items: &str,
    room: &str,
    why: &str,
) -> Result<i32, String> {
    let urgent = human_urgent(pass, items).unwrap_or_default();
    if urgent.is_empty() || !gate_with(pass, |p| p.run.human_pass = true)?.is_empty() {
        return Ok(FLOOR_SHUT);
    }
    say(
        "fleet-dispatch",
        &format!("{why}; the human's urgent items and asks start past the weekly pace"),
    );
    pass.run.human_pass = true;
    let rc = start_items(pass, &urgent, room);
    pass.run.human_pass = false;
    rc
}

/// short_floor_start <item json lines> <room> <why> -- start the short items among them (`store
/// short-item`) past <why> once nothing but the weekly pace holds them; the hold stands. FLOOR_SHUT when
/// there is no room, none is short or another gate holds.
pub(crate) fn short_floor_start(
    pass: &mut Pass,
    items: &str,
    room: &str,
    why: &str,
) -> Result<i32, String> {
    if room.parse::<i64>().unwrap_or(0) <= 0 {
        return Ok(FLOOR_SHUT);
    }
    let short: Vec<String> = items
        .lines()
        .filter_map(json::parse)
        .filter(|it| *it.at("short") == Value::Bool(true))
        .map(|it| it.to_json())
        .collect();
    if short.is_empty() || !gate_with(pass, |p| p.pace.short_pass = true)?.is_empty() {
        return Ok(FLOOR_SHUT);
    }
    say("fleet-dispatch", &format!("{why}; the items of a class under its classes.json min_live start past the weekly pace"));
    pass.pace.short_pass = true;
    let rc = start_items(pass, &short.join("\n"), room);
    pass.pace.short_pass = false;
    rc
}

/// acct_rows -> the `claude-acct room --json` answer the caller already read (ACCT_ROWS), else the one the
/// round's pick read (PICK_ACCT_ROWS), else one asked now, with the round's pending picks and base (acct_env).
pub fn acct_rows(pass: &Pass) -> String {
    let p = &pass.pace;
    if !p.acct_rows.is_empty() {
        return p.acct_rows.clone();
    }
    if !p.pick_acct_rows.is_empty() {
        return p.pick_acct_rows.clone();
    }
    let call = super::kickround::acct_env(pass)
        .into_iter()
        .fold(crate::acct::TOOL.call(&["room", "--json"]), |c, (k, v)| {
            c.env(k, &v)
        });
    sys::call_ran(call).out.trim_end_matches('\n').to_owned()
}

/// shared_read <key> <read> -> the read's answer, once a round of picks: the first call in the round
/// (PICK_SHARE open) runs it and keeps its answer under <key>, each later call of the round replays it, a
/// failed read too; with no round open, it runs now. Only a read no pick of the round changes goes through
/// it: nothing launches until the round's picks end. Why: a 13-start queue step spent about 45 s reading
/// the same started events, ladder rows and routes once a pick (ar-9334, ar-9444).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "lib/pass.sh calls its bash twin until P239 ports the entry"
    )
)]
pub(crate) fn shared_read(
    pass: &mut Pass,
    key: &str,
    read: impl FnOnce(&mut Pass) -> Result<String, String>,
) -> Result<String, String> {
    if let Some(kept) = pass.pace.pick_share.as_ref().and_then(|s| s.get(key)) {
        return kept.clone();
    }
    let answer = read(pass);
    if let Some(share) = pass.pace.pick_share.as_mut() {
        share.insert(key.to_owned(), answer.clone());
    }
    answer
}

/// acct_room -> the account a run start may take, from claude-acct's published answer, read once a step
/// (ACCT_ROWS, acct_rows): the best account with room; while a floor is open and there is none, the best
/// refused for its pace alone. Sets ACCT_DIR (empty for the main account), ACCT_WHY (claude-acct's refusal,
/// plus why an open floor lifted none) when none may, and ACCT_PAST_PACE when the start goes past an
/// account's pace. 0 when one may, 1 when none may, 2 when none may and an account cannot be read or
/// claude-acct gave no answer.
pub fn acct_room(pass: &mut Pass) -> i32 {
    let rows = acct_rows(pass);
    let p = &mut pass.pace;
    (p.acct_dir, p.acct_why, p.acct_past_pace) = (String::new(), String::new(), false);
    p.acct_rows = rows;
    let floor = if pass.run.human_pass {
        "human"
    } else if p.short_pass {
        "class"
    } else {
        ""
    };
    match acct_pick(
        &json::parse(p.acct_rows.trim()).unwrap_or(Value::Null),
        floor,
    ) {
        Pick::Account(past, dir) => {
            (p.acct_past_pace, p.acct_dir) = (past, dir);
            0
        }
        Pick::Unread => {
            p.acct_rows.clear();
            p.acct_why = "claude-acct room --json gave no answer".into();
            2
        }
        Pick::None(unread, why) => {
            p.acct_why = why;
            if unread {
                2
            } else {
                1
            }
        }
    }
}

/// held_on <op> <read> -> the read's answer, or a hold when it failed: a gate that cannot be read holds,
/// never reads as open. Its error goes to stderr. (The bash took the command to run; a Rust caller hands
/// over the read's result.)
pub fn held_on(op: &str, read: Result<String, String>) -> String {
    read.unwrap_or_else(|e| {
        eprintln!("{e}");
        format!("held: store {op} failed, so this gate cannot be read")
    })
}

/// load_read <op> -> one of the load ops (load.rs) over this pass's settings, with the chain record when
/// the op counts recent starts (an unread record fails it closed).
fn load_read(pass: &Pass, op: &str) -> Result<String, String> {
    let p = &pass.pace;
    let (rc, log) = snap::record(&p.scratch, &p.notes_ingest);
    let record = (rc == 0).then_some(log.as_str());
    // --fresh: the starts no event records yet, a dry run's would-starts and the round's and serve's pending ones.
    let fresh = if pass.dry { pass.run.started } else { 0 } + p.start_pending + p.launching_n;
    let lands: String = p
        .land_started
        .iter()
        .map(|(u, at)| format!("{u}={at} "))
        .collect();
    let c = call(
        op,
        vec![
            ("--cores", pace_cores()),
            (
                "--record",
                if record.is_some() { "ok" } else { "unread" }.into(),
            ),
            ("--max", p.max_load.clone()),
            ("--settle-min", p.wake_settle_min.clone()),
            ("--loadavg", p.loadavg.clone()),
            ("--proc-stat", p.proc_stat.clone()),
            ("--cpus", p.cpus_allowed.clone()),
            ("--all-cpus", nproc(true)),
            ("--samples", p.cpu_samples.clone()),
            ("--fresh", fresh.to_string()),
            ("--lands", lands),
        ],
    );
    if op == "machine-why" {
        load::machine_why(&c, record)
    } else {
        Ok(load::load_why(&c, record)?.unwrap_or_default())
    }
}

/// load_why -> why the load holds a start, or nothing.
pub fn load_why(pass: &Pass) -> String {
    held_on("load-why", load_read(pass, "load-why"))
}

/// machine_why -> fleet-assess's hold and load_why's: gate reads it whole, pick_item per start.
pub fn machine_why(pass: &Pass) -> String {
    held_on("machine-why", load_read(pass, "machine-why"))
}

/// machine_here_why -> machine_why while no fleet worker takes a session (remote_open), else nothing: this
/// machine's own pace holds only a start here, so while a worker takes one the pass goes on and pick_item
/// places each item on whichever is open.
pub fn machine_here_why(pass: &mut Pass) -> String {
    let mach = machine_why(pass);
    if !mach.is_empty() && remote_open(pass) == Ok(0) {
        return String::new();
    }
    mach
}

/// cluster_words -> why cluster work waits (`fleet-shepherd infra`'s line): nothing while the k3s cluster
/// reads green.
pub fn cluster_words() -> String {
    crate::shepherd::infra::infra_now().unwrap_or_default()
}

/// workflow_scope_why <item json> <host, empty for here> -> why that machine cannot push the item's workflow
/// change, or nothing (route.rs). Most items name no such tag, so one is not asked about.
pub fn workflow_scope_why(pass: &mut Pass, item: &str, host: &str) -> String {
    if !item.contains("needs:workflow-scope") {
        return String::new();
    }
    pass.pace.place_item = item.to_owned();
    let read = place_store(pass, &["workflow-scope-why", "--host", host]);
    pass.pace.place_item.clear();
    held_on("workflow-scope-why", read)
}

/// load_gateway_down -- GATEWAY_DOWN and CLUSTER_WORDS (which pick_item holds cluster work on), read once a
/// pass (cmd_run clears GATEWAY_READ). GATEWAY_DOWN: why the gateway cannot serve a run while the cluster is
/// red or unreadable, else nothing (marks.rs). A start that spends the gateway waits on it.
pub fn load_gateway_down(pass: &mut Pass) -> Result<i32, String> {
    let harnesses = pass.harnesses.clone();
    let p = &mut pass.pace;
    if p.gateway_read {
        return Ok(0);
    }
    (p.gateway_read, p.gateway_down) = (true, String::new());
    p.cluster_words = cluster_words();
    if p.cluster_words.is_empty() {
        return Ok(0);
    }
    if let Some(down) = marks::gateway_why(&harnesses, marks::curl) {
        p.gateway_down = format!("{}, and {down}", p.cluster_words);
    }
    Ok(0)
}

/// gate -> why this pass must not start anything, or nothing when it may (gate.rs: a hold or a restore walk
/// alone, else every closed gate, "; "-joined). Findings are not here: one is about a pool or a repo, so
/// pick_item asks them per item. A nightly red is deliberately not here: nightlies stay red while sessions
/// merge normally, and the shepherd's NIGHTLY row handles it. TRAINEE_GATE reads neither the Claude accounts
/// nor this machine's load: a trainee start spends its own free source, which route checks, and pick_item
/// judges the load of the host it places on (ar-3507).
pub fn gate(pass: &mut Pass) -> Result<String, String> {
    // Every bash caller ran `$(gate)`, a subshell, so the account pick it makes (ACCT_*) never reached
    // the pass; keep that isolation here, for every caller.
    let p = &pass.pace;
    let kept = (
        p.acct_rows.clone(),
        p.acct_dir.clone(),
        p.acct_why.clone(),
        p.acct_past_pace,
    );
    let why = gate_verdict(pass);
    let p = &mut pass.pace;
    (p.acct_rows, p.acct_dir, p.acct_why, p.acct_past_pace) = kept;
    why
}

fn gate_verdict(pass: &mut Pass) -> Result<String, String> {
    let held = gates::hold_why(pass.run.review_pass);
    if !held.is_empty() {
        return Ok(held);
    }
    let (mut room, mut mach) = (0, String::new());
    if !pass.pace.trainee_gate {
        // The verdict's own words say which account is short and why (ACCT_WHY); keep them.
        room = acct_room(pass);
        mach = machine_here_why(pass);
    }
    let p = &pass.pace;
    let other = || gates::another_has_room(&pass.harnesses, &p.acct_rows);
    Ok(gates::gate_why(
        &room.to_string(),
        &p.acct_why,
        other,
        &mach,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gate read that failed holds the start instead of reading as open (ar-11231; was
    /// tests/unit/dispatch_gate_unread.bats over lib/pace.sh).
    #[test]
    fn a_failed_gate_read_holds_and_a_good_one_is_its_answer() {
        assert_eq!(
            held_on("load-why", Err("store load-why exited 64".into())),
            "held: store load-why failed, so this gate cannot be read"
        );
        assert_eq!(held_on("load-why", Ok(String::new())), "");
        assert_eq!(held_on("machine-why", Ok("load 9".into())), "load 9");
    }

    #[test]
    fn a_headline_is_the_title_else_the_first_task_line() {
        let it = |s: &str| json::parse(s).unwrap();
        assert_eq!(
            item_headline(&it(r#"{"title":"fix it","task":"x"}"#)),
            "fix it"
        );
        assert_eq!(
            item_headline(&it(r#"{"title":" ","task":"\n  do this\nthen"}"#)),
            "do this"
        );
        // NEGATIVE CONTROL: nothing to read is nothing
        assert_eq!(item_headline(&it(r#"{}"#)), "");
    }

    #[test]
    fn a_count_reads_as_jq_tostring() {
        assert_eq!(count_text(&json::parse("3").unwrap()), "3");
        assert_eq!(count_text(&Value::Str("4".into())), "4");
        // NEGATIVE CONTROL: a missing count is empty, never "null"
        assert_eq!(count_text(&Value::Null), "");
    }

    #[test]
    fn a_round_replays_its_first_read_and_no_round_reads_each_time() {
        let mut pass = Pass::default();
        let n = std::cell::Cell::new(0);
        let read = |_: &mut Pass| {
            n.set(n.get() + 1);
            Err::<String, String>("refused".into())
        };
        pass.pace.pick_share = Some(HashMap::new());
        assert_eq!(shared_read(&mut pass, "k", read), Err("refused".into()));
        assert_eq!(shared_read(&mut pass, "k", read), Err("refused".into()));
        assert_eq!(n.get(), 1);
        // NEGATIVE CONTROL: with no round open every call reads
        pass.pace.pick_share = None;
        let _ = shared_read(&mut pass, "k", read);
        let _ = shared_read(&mut pass, "k", read);
        assert_eq!(n.get(), 3);
    }

    #[test]
    fn host_free_is_the_rooms_slots_less_what_starts_took() {
        let mut pass = Pass::default();
        pass.host_room.insert("w".into(), "4 1 50 2 ok".into());
        pass.host_taken.insert("w".into(), 1);
        assert_eq!(host_free(&pass, "w"), 3);
        // NEGATIVE CONTROL: a machine with no room read has none
        assert_eq!(host_free(&pass, "x"), 0);
    }

    #[test]
    fn a_runners_own_room_is_read_afresh_with_nothing_taken() {
        let mut pass = Pass {
            fleet_host: "me".into(),
            ..Pass::default()
        };
        pass.host_taken.insert("me".into(), 3);
        fill_own_row(&mut pass, "4 1 50 2 ok");
        assert_eq!(pass.host_room["me"], "4 1 50 2 ok");
        // Filling the row keeps what this pass took; own_room is the start of a pass, so it clears it.
        assert_eq!(host_free(&pass, "me"), 1);
        assert_eq!(own_room(&mut pass, "4 1 50 2 ok"), Ok(0));
        assert_eq!((pass.pace.units_free, pass.host_taken["me"]), (4, 0));
    }

    #[test]
    fn a_kick_caches_its_reads_under_its_scratch_and_any_other_pass_does_not() {
        let mut pass = Pass::default();
        pass.run.kick = true;
        assert_eq!(kick_cache(&pass, "room"), "");
        pass.pace.scratch = "/s".into();
        assert_eq!(kick_cache(&pass, "room"), "/s/kick-room");
        pass.run.kick = false;
        assert_eq!(kick_cache(&pass, "room"), "");
    }

    #[test]
    fn the_account_rows_of_the_pick_are_read_once_and_the_gates_own_come_first() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("room --json", "fresh\n");
        let mut pass = Pass::default();
        assert_eq!(acct_rows(&pass), "fresh");
        pass.pace.pick_acct_rows = "pick".into();
        assert_eq!(acct_rows(&pass), "pick");
        pass.pace.acct_rows = "gate".into();
        assert_eq!(acct_rows(&pass), "gate");
        assert_eq!(s.count("room --json"), 1, "{:?}", s.log());
    }

    #[test]
    fn an_account_read_with_no_answer_is_unread_and_keeps_no_rows() {
        let s = fleet_base::test_util::calls::Script::new();
        s.on("room --json", 1, "", "");
        let mut pass = Pass::default();
        pass.pace.acct_dir = "/old".into();
        pass.pace.acct_past_pace = true;
        assert_eq!(acct_room(&mut pass), 2);
        let p = &pass.pace;
        assert_eq!(p.acct_why, "claude-acct room --json gave no answer");
        // The last pick's account is gone with it: a start would land on an account no read backs.
        assert!(p.acct_dir.is_empty() && !p.acct_past_pace && p.acct_rows.is_empty());
    }

    #[test]
    fn a_floor_with_nothing_it_lifts_stays_shut_and_asks_no_gate() {
        // Every gate asks the machine, and this script answers none.
        let _s = fleet_base::test_util::calls::Script::new();
        let mut pass = Pass::default();
        let short = r#"{"slug":"a","short":true}"#;
        let plain = r#"{"slug":"a","tags":"validate"}"#;
        let why = "held (agent-hold dispatch) by x";
        for room in ["0", "-1", ""] {
            assert_eq!(
                short_floor_start(&mut pass, short, room, why),
                Ok(FLOOR_SHUT)
            );
        }
        assert_eq!(
            short_floor_start(&mut pass, plain, "2", why),
            Ok(FLOOR_SHUT)
        );
        // A review starts past the dispatch hold alone, and only a review does.
        let load = "load 9";
        assert_eq!(
            review_floor_start(&mut pass, plain, "2", load),
            Ok(FLOOR_SHUT)
        );
        assert_eq!(
            review_floor_start(&mut pass, short, "2", why),
            Ok(FLOOR_SHUT)
        );
    }
}
