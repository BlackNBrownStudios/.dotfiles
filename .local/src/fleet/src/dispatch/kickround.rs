//! The round state of the fleet-dispatch switch-over (P237b, branch `port/dispatch-switch`): lib/queue.sh's
//! round of picks (start_round_pick, round_picks, pick_item, pick_stop, held_settle, claude_only_skip,
//! start_units) and lib/hosts.sh's place_store, over one `Round` the bash kept in start_items' locals and
//! the pass's globals. The launch half (start_items, start_round_run) is kicklaunch.rs (P237c), over the
//! same `Round`; start_item_prep (P237e) fills each pick's slot.
//!
//! A store op runs in this process, its stdin the machine table and its environment the pass's state
//! (`route_env`), as route_store handed both to a child: the op's own function, never a second copy.

use super::kickcycle::{item_skip, kick_yields, start_item_prep, trainee_load};
use super::kickearly::{abandon_early, launch_early};
use super::kicklaunch::Launch;
use super::kickpace::{acct_room, acct_rows, fill_own_row, gate, load_gateway_down, machine_why};
use super::pass::{room_flush, settle};
use super::reap::oom_ask;
use super::startrows::{item_units, pick_stop as stop_for, PickStop, Stop};
use super::switch::Pass;
use super::{held, place, runnow, sys};
use crate::kept::Tool;
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// `fleet-dispatch store <op>`, run in this process.
pub(super) const STORE: Tool = Tool::new("fleet-dispatch", super::cli::run);

/// The one NO_ROUTE entry claude_only_skip keeps for every item claude alone may run.
const CLAUDE_ONLY_NO_ROUTE: &str = " claude alone may run (claude: no account has room)";

/// lib/hosts.sh's machine table, the maps `place_map` writes and `probe_hosts` (P238) fills; HOST_ROOM and
/// HOST_TAKEN are `Pass::host_room` and `Pass::host_taken`. The rest is the caller's own locals place_store
/// hands the op.
#[derive(Default)]
pub struct Place {
    /// HOST_PROBE, HOST_KIT, HOST_HARN, HOST_HARN_WHY, HOST_MISSING, HOST_MEM and _slot_full, by machine.
    pub probe: BTreeMap<String, String>,
    pub kit: BTreeMap<String, String>,
    pub harn: BTreeMap<String, String>,
    pub harn_why: BTreeMap<String, String>,
    pub missing: BTreeMap<String, String>,
    pub mem: BTreeMap<String, String>,
    pub slot_full: BTreeMap<String, String>,
    /// HOST_BOOKED: the cluster's pod bookings, read once.
    pub booked: String,
    /// SELF_PACE, PLACE_QUEUE, PLACE_OWN, PLACE_FAILS and PICK_ITEMS, the locals of the caller of place_store.
    pub self_pace: String,
    pub queue: String,
    pub own: String,
    pub fails: String,
    pub items: String,
}

/// One pick of a round: the bash's r_it, r_host, r_slug, r_harness, r_floor, r_verdict, r_acct, r_model and
/// r_paced at one index. start_item_prep (P237e) fills it, start_item_launch and start_item_done (P237c) read it.
#[derive(Default, Clone)]
pub struct RoundPick {
    pub it: String,
    pub host: String,
    pub slug: String,
    pub harness: String,
    pub floor: String,
    pub verdict: String,
    pub acct: String,
    pub model: String,
    pub paced: bool,
    /// The pick left its round unlaunched (round_slot_hold, a stop between waves): the bash's `unset` of its index.
    pub gone: bool,
}

/// What a round of picks holds between its steps: start_items' locals and the pass's globals that
/// pick_item, pick_stop and the launch read.
#[derive(Default)]
pub struct Round {
    /// start_items' `items` (what is left to pick) and `pool` (the items behind the last pick), `room`, and
    /// its counters: n started, taken, late_held, slot_held and live_held.
    pub items: Vec<Value>,
    pub pool: Vec<Value>,
    pub room: i64,
    pub n: i64,
    pub taken: i64,
    pub late_held: i64,
    pub slot_held: i64,
    pub live_held: i64,
    /// `unrouted`: this start_items call left an item with no source with room.
    pub unrouted: bool,
    /// `gated`, `usage` and `yielded`: why the round's picks ended.
    pub gated: String,
    pub usage: bool,
    pub yielded: bool,
    /// The picks of the round not launched yet.
    pub picks: Vec<RoundPick>,
    /// The launches begun as their picks were placed (launch_early, ar-12890), and the scratch dir their output
    /// goes to; start_round_run takes both as the start of its first wave.
    pub(super) early: Vec<Launch>,
    pub(super) early_dir: Option<PathBuf>,
    /// PICKED, PLACE_HOST, PICK_WHY, PICK_FULL and PICK_RESERVED: pick_item's answer.
    pub picked: String,
    pub place_host: String,
    pub pick_why: String,
    pub pick_full: bool,
    pub pick_reserved: String,
    /// ACCT_RC: the account read of the pick in hand (acct_room's rc), which the route ops read.
    pub acct_rc: i32,
    /// PICK_SHARE's directory while a round of picks is open, the route ops' own reads kept there.
    pub pick_share: Option<PathBuf>,
    /// CLAUDE_ACCT_PENDING: each pick of the round not launched, `<harness>\t<account>\n`, on its account.
    pub acct_pending: String,
    /// LAUNCHING_ACCT: the launches a kick serve's round still has running, in the same form.
    pub launching_acct: String,
    /// HELD_FALLS_THROUGH, TRAINEE_PASS, BATCH_PASS and FLOOR_QUIET: the pass's floor and what it does with a held pick.
    pub held_falls_through: bool,
    pub trainee_pass: bool,
    pub batch_pass: bool,
    pub floor_quiet: bool,
    /// KICK_SERVING: this round is a kick's serve beside another round's launches.
    pub kick_serving: bool,
    /// START_FAILED: the slugs whose launch failed this process, a space between; START_FAILED_WHY the last one's reason.
    pub start_failed: String,
    pub start_failed_why: String,
    /// start_items' `fails` (launches failed in a row with none started between) and `rd_pick` (the seconds of
    /// the round's picks, which its steps line says).
    pub fails: i64,
    pub rd_pick: u64,
    /// When this start_items call began, its items read before it: a store push begun since carries them.
    pub read_at: Option<std::time::Instant>,
    /// round_wait's `serve_started`: the slugs a serve beside its launches started, which its round skips.
    pub serve_started: String,
    /// The wake file's mtime as the kick's queue read found it (kick_start's queue_seen, else KICK_SEEN): a
    /// round serves only a wake after it. P237d sets it.
    pub wake_seen: String,
}

/// One `.join("\n")` of an item list, the form the ops read their items in.
pub(super) fn lines(items: &[Value]) -> String {
    items
        .iter()
        .map(Value::to_json)
        .collect::<Vec<_>>()
        .join("\n")
}

fn slug_of(item: &str) -> String {
    json::parse(item.trim())
        .map(|v| v.at("slug").text())
        .unwrap_or_default()
}

/// The account read a step keeps (ACCT_ROWS, ACCT_DIR, ACCT_WHY, ACCT_PAST_PACE and ACCT_RC), set aside
/// while a function runs with its own: the bash's `local` of the same names.
pub(super) struct Acct(String, String, String, bool, i32);

impl Acct {
    pub(super) fn clear(pass: &mut Pass) -> Acct {
        let p = &mut pass.pace;
        Acct(
            std::mem::take(&mut p.acct_rows),
            std::mem::take(&mut p.acct_dir),
            std::mem::take(&mut p.acct_why),
            std::mem::take(&mut p.acct_past_pace),
            std::mem::take(&mut pass.round.acct_rc),
        )
    }

    pub(super) fn restore(self, pass: &mut Pass) {
        let p = &mut pass.pace;
        (p.acct_rows, p.acct_dir, p.acct_why, p.acct_past_pace) = (self.0, self.1, self.2, self.3);
        pass.round.acct_rc = self.4;
    }
}

/// lib/hosts.sh:40 `probed_workers` -> the workers the last probe_hosts read, one a line: HOST_PROBE without
/// this machine's own row.
pub fn probed_workers(pass: &mut Pass) -> Result<String, String> {
    let me = &pass.fleet_host;
    let workers: Vec<&str> = pass
        .place
        .probe
        .keys()
        .map(String::as_str)
        .filter(|h| h != me)
        .collect();
    Ok(workers.join("\n"))
}

/// route_store's environment: the pass's state the ops read as variables, for the call alone.
fn route_env(pass: &Pass) -> Vec<(&'static str, String)> {
    let (p, r) = (&pass.pace, &pass.round);
    let mut env = vec![
        ("ACCT_ROWS", p.acct_rows.clone()),
        ("ACCT_RC", r.acct_rc.to_string()),
        ("ACCT_DIR", p.acct_dir.clone()),
        ("GATEWAY_DOWN", p.gateway_down.clone()),
        ("TRAINEE_PASS", u8::from(r.trainee_pass).to_string()),
    ];
    if let Some(dir) = &r.pick_share {
        env.push(("PICK_SHARE", dir.display().to_string()));
    }
    env.extend(acct_env(pass));
    env
}

/// What a room read in a round reads beside the room (the bash round's `local -x`): the picks not launched yet,
/// on their accounts (CLAUDE_ACCT_PENDING), and the round's one read of the room inputs (CLAUDE_ACCT_BASE).
/// Outside a round, nothing is pending and there is no base.
pub(super) fn acct_env(pass: &Pass) -> Vec<(&'static str, String)> {
    let r = &pass.round;
    let mut env = vec![("CLAUDE_ACCT_PENDING", r.acct_pending.clone())];
    if let Some(dir) = &r.pick_share {
        env.push(("CLAUDE_ACCT_BASE", format!("{}/acct-base", dir.display())));
    }
    env
}

/// lib/hosts.sh:19 `place_store` <store op> [args] -> an op over the machine table: the last probe_hosts, the
/// pass's starts since, and the caller's own locals (place.rs). Err when the op failed (any exit but its
/// answers 0 and 1, so a caller's hold gate fails closed); the op's own exit 1 is an answer, in the text.
pub fn place_store(pass: &mut Pass, args: &[&str]) -> Result<String, String> {
    let ran = place_ran(pass, args)?;
    Ok(ran.out.trim_end_matches('\n').to_owned())
}

/// place_store's exit, for an op whose answer is its rc 0 or 1 (remote-open).
pub(super) fn place_rc(pass: &Pass, args: &[&str]) -> Result<i32, String> {
    Ok(place_ran(pass, args)?.rc)
}

/// place_store's run: the op's own answers 0 and 1, with what it said on stderr passed on; any other exit is Err.
pub(super) fn place_ran(pass: &Pass, args: &[&str]) -> Result<crate::kept::Ran, String> {
    let ran = place_call(pass, args).run();
    if !matches!(ran.rc, 0 | 1) {
        return Err(format!(
            "store {} exited {}: {}",
            args.first().unwrap_or(&""),
            ran.rc,
            ran.err.trim()
        ));
    }
    print_err(&ran.err);
    Ok(ran)
}

/// What an op said on stderr goes to ours, as a child's did.
fn print_err(err: &str) {
    if !err.is_empty() {
        eprint!("{err}");
    }
}

/// The call place_store runs: the op with the table on stdin and the pass's state in its environment.
fn place_call(pass: &Pass, args: &[&str]) -> crate::kept::Call {
    let (table, env) = place_input(pass);
    let mut call = STORE.call(args).stdin(&table);
    for (k, v) in env {
        call = call.env(k, &v);
    }
    call
}

/// What place_store hands an op: the machine table (place.rs) for its stdin, and the pass's state for its
/// environment (route_env). A round's launch (kicklaunch.rs) hands `store start` the same.
pub(super) fn place_input(pass: &Pass) -> (String, Vec<(&'static str, String)>) {
    let pl = &pass.place;
    let pairs = |m: &HashMap<String, String>| -> BTreeMap<String, String> {
        m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let taken: BTreeMap<String, String> = pass
        .host_taken
        .iter()
        .map(|(k, v)| (k.clone(), v.to_string()))
        .collect();
    let var: BTreeMap<String, String> = [
        ("booked", pl.booked.clone()),
        ("self_pace", pl.self_pace.clone()),
        ("units_free", pass.pace.units_free.to_string()),
        ("item", pass.pace.place_item.clone()),
        ("queue", pl.queue.clone()),
        ("own", pl.own.clone()),
        ("fails", pl.fails.clone()),
        ("items", pl.items.clone()),
        ("cluster", pass.pace.cluster_words.clone()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let maps: BTreeMap<String, BTreeMap<String, String>> = [
        ("probe", pl.probe.clone()),
        ("kit", pl.kit.clone()),
        ("harn", pl.harn.clone()),
        ("harn_why", pl.harn_why.clone()),
        ("room", pairs(&pass.host_room)),
        ("taken", taken),
        ("missing", pl.missing.clone()),
        ("mem", pl.mem.clone()),
        ("slot_full", pl.slot_full.clone()),
        ("var", var),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let names: Vec<&str> = maps.keys().map(String::as_str).collect();
    (place::maps_text(&maps, &names), route_env(pass))
}

/// lib/queue.sh:161 `start_units` <item json> <host> <sign> -- take (-1) or give back (1) the run units an
/// item's start holds: its row's (host_taken; '' is this machine's) and, for a start here, this runner's
/// pace units (UNITS_FREE). start_items takes them at the pick, so the next pick of its round sees them
/// gone, and gives them back for a launch that did not start.
pub fn start_units(pass: &mut Pass, item: &str, host: &str, sign: i64) {
    let it = json::parse(item.trim()).unwrap_or(Value::Null);
    let units = i64::from(item_units(&it));
    let h = if host.is_empty() {
        pass.fleet_host.clone()
    } else {
        host.to_owned()
    };
    *pass.host_taken.entry(h).or_insert(0) -= sign * units;
    if host.is_empty() {
        pass.pace.units_free += sign * units;
    }
}

/// lib/queue.sh:236 `held_settle` <why> -- a pass held a queue item it could start: under HELD_FALLS_THROUGH
/// cmd_run goes on to the board and settles the pass there, BLOCKED by this unless a row starts; otherwise
/// it is BLOCKED now.
pub fn held_settle(pass: &mut Pass, why: &str) -> Result<(), String> {
    if pass.round.held_falls_through {
        pass.run.queue_held = why.to_owned();
        say("fleet-dispatch", why);
    } else {
        settle(pass, "BLOCKED", why)?;
    }
    Ok(())
}

/// lib/queue.sh:222 `pick_stop` -- say or settle why pick_item started nothing more (PICK_WHY), once a round
/// has no launch pending, as startrows.rs pick_stop decides from the round's facts.
pub fn pick_stop(pass: &mut Pass) -> Result<(), String> {
    let r = &pass.round;
    let no_route: Vec<&str> = pass.run.no_route.iter().map(String::as_str).collect();
    let (act, why) = stop_for(&PickStop {
        why: &r.pick_why,
        unrouted: r.unrouted,
        no_room: &pass.run.no_room,
        no_route: &no_route,
        started: r.n,
        full: r.pick_full,
        falls: r.held_falls_through,
    });
    let held = if why.is_empty() {
        r.pick_why.clone()
    } else {
        why.clone()
    };
    pass.run.room_held = held.clone(); // what held the room read's picks (room_flush)
    match act {
        Stop::Say => say("fleet-dispatch", &why),
        Stop::Noop => {
            settle(pass, "NOOP", &why)?;
        }
        Stop::Checkout => {
            pass.run.checkout_held = why.clone();
            say("fleet-dispatch", &why);
        }
        Stop::Held => held_settle(pass, &held)?,
    }
    Ok(())
}

/// lib/queue.sh:136 `claude_only_skip` -- start_items' items less those claude alone may run while no Claude
/// account has room (acct_room rc 1), each held as "room" (item_skip) with one say line and one NO_ROUTE entry
/// for them all. Routed, each was refused the same way, about 3 s an item through pick_item and
/// start_item_prep, so a kick round over about 100 ran 47 min (ar-8640). Read once a call. Not in a dry run,
/// which routes nothing, nor on the trainee floor.
pub(crate) fn claude_only_skip(pass: &mut Pass) -> Result<(), String> {
    if pass.dry || pass.round.trainee_pass || pass.round.items.is_empty() {
        return Ok(());
    }
    let ttl = pass.pace.lane_ttl.parse::<i64>().map_err(|_| {
        format!(
            "LANE_FALLBACK_TTL {:?} is no number of seconds",
            pass.pace.lane_ttl
        )
    })?;
    let drop = held::claude_only_of(
        &pass.round.items,
        &pass.pace.lane_cache,
        ttl,
        pass.pace.short_pass,
    );
    if drop.is_empty() {
        return Ok(());
    }
    let kept = Acct::clear(pass);
    let rc = acct_room(pass);
    let why = pass.pace.acct_why.clone();
    kept.restore(pass);
    if rc != 1 {
        return Ok(());
    }
    let gone: Vec<String> = drop.iter().map(|i| i.at("slug").text()).collect();
    pass.round.items = runnow::item_without(&pass.round.items, &gone)
        .into_iter()
        .cloned()
        .collect();
    stamp_room_skips(pass, &drop)?;
    let k = drop.len();
    say(
        "fleet-dispatch",
        &format!(
            "not routed: {} claude alone may run, as no account has room ({why})",
            agent_core::fmt::plural(k, "queue item", "queue items")
        ),
    );
    // One entry a pass: a pass's later start_items (the fill's) replaces an earlier one's.
    let run = &mut pass.run;
    run.no_route.retain(|e| !e.ends_with(CLAUDE_ONLY_NO_ROUTE));
    run.no_route.push(format!(
        "{}{CLAUDE_ONLY_NO_ROUTE}",
        agent_core::fmt::counted(k, "item")
    ));
    run.no_room = why;
    pass.round.unrouted = true;
    Ok(())
}

/// Only the items not stamped "room" yet get an item_skip: its own read is a process an item.
fn stamp_room_skips(pass: &mut Pass, drop: &[Value]) -> Result<(), String> {
    let stamped: Vec<String> = std::fs::read_to_string(sys::item_skips())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, kind)| kind.split('\t').next() == Some("room"))
        .map(|(slug, _)| slug.to_owned())
        .collect();
    for it in drop
        .iter()
        .filter(|i| !stamped.contains(&i.at("slug").text()))
    {
        item_skip(pass, &it.to_json(), "room", "", "")?;
    }
    Ok(())
}

/// lib/queue.sh:534 `pick_item` <item json lines> -- PICKED is the first item that has a place and nothing
/// holds, PLACE_HOST its place (empty: a start here), or rc 1 with the reason in PICK_WHY when every one is
/// held; PICK_RESERVED is the first urgent item or fresh ask waiting only on run units, whose free units a
/// later item may not take, and PICK_FULL is 1 when units alone held them all. The pick is the store op
/// pick-item (pick.rs, which says what holds an item and in what order); this reads what it reads from the
/// pass's own state first: the account room (acct_room, for the route of each item's harness), this
/// machine's row, and its pace (machine_why) when there are fleet workers to go to or on the trainee floor,
/// the trainee lane and the cluster. Each held item gets its item_skip record (and a dry pass's "waits" line),
/// and one OOM-killed here that no worker takes asks the human once (oom_ask, ar-11286).
pub fn pick_item(pass: &mut Pass, items: &[Value]) -> Result<i32, String> {
    // SELF_PACE, PLACE_ITEM and PICK_ITEMS are pick_item's locals: no later op reads this pick's
    let kept = Acct::clear(pass);
    let (own, pace) = (
        pass.place.items.clone(),
        std::mem::take(&mut pass.place.self_pace),
    );
    let item = std::mem::take(&mut pass.pace.place_item);
    let rc = pick_read(pass, items);
    kept.restore(pass);
    (pass.place.items, pass.place.self_pace, pass.pace.place_item) = (own, pace, item);
    rc
}

fn pick_read(pass: &mut Pass, items: &[Value]) -> Result<i32, String> {
    pick_prep(pass, items)?;
    let now = fleet_base::clock::now().to_string();
    let fresh = pass.pace.ask_fresh_h.clone();
    let records = place_store(pass, &["pick-item", "--now", &now, "--fresh-h", &fresh]);
    // a store op that failed: fail closed, no whole pick record, no start
    let f = pick_records(pass, &records.unwrap_or_default())?;
    let r = &mut pass.round;
    (r.picked, r.place_host, r.pick_why) = (f[1].clone(), f[2].clone(), f[3].clone());
    (r.pick_full, r.pick_reserved) = (f[4] == "1", f[5].clone());
    Ok(f[0].parse().unwrap_or(1))
}

/// The reads pick-item takes from the pass's own state, each once a pick.
fn pick_prep(pass: &mut Pass, items: &[Value]) -> Result<(), String> {
    pass.place.items = lines(items);
    pass.place.self_pace.clear();
    pass.pace.place_item.clear();
    let workers = probed_workers(pass)?;
    let (me, floor) = (pass.fleet_host.clone(), pass.round.trainee_pass);
    if !workers.is_empty() || pass.place.kit.contains_key(&me) {
        pass.round.acct_rc = acct_room(pass);
    }
    if !pass.host_room.contains_key(&me) {
        fill_own_row(pass, "");
    }
    if !workers.is_empty() || floor {
        pass.place.self_pace = machine_why(pass);
    }
    trainee_load(pass)?; // here, not in the op, so the pass reads each once
    load_gateway_down(pass).map(drop)
}

/// pick-item's NUL records: each skip and oom acted on, the pick's six fields returned (a held reply when
/// the op gave none).
fn pick_records(pass: &mut Pass, text: &str) -> Result<Vec<String>, String> {
    let mut f: Vec<String> = Vec::new();
    let mut recs = text.split('\0');
    while let Some(rec) = recs.next() {
        match rec {
            "skip" => {
                let mut n = || recs.next().unwrap_or_default().to_owned();
                let (it, kind, cause, why) = (n(), n(), n(), n());
                if pass.dry {
                    say(
                        "fleet-dispatch",
                        &format!("queue item {} waits: {why}", slug_of(&it)),
                    );
                }
                item_skip(pass, &it, &kind, "", &cause)?;
            }
            "oom" => {
                let it = recs.next().unwrap_or_default().to_owned();
                oom_ask(pass, &it)?;
            }
            "pick" => {
                f = (0..6)
                    .map_while(|_| recs.next().map(str::to_owned))
                    .collect();
            }
            _ => {}
        }
    }
    if f.len() != 6 {
        f = [
            "1",
            "",
            "",
            "held: store pick-item failed, so no item can be picked",
            "0",
            "",
        ]
        .map(String::from)
        .to_vec();
    }
    Ok(f)
}

/// lib/queue.sh:179 `round_picks` -- start_round_pick's picks, in the round it opened. A later pick reads
/// only its pool, the items behind the last pick and the one it reserved units for (PICK_RESERVED):
/// pick_item takes the first item nothing holds, and a round only takes units, slots and account room until
/// it launches, so each item ahead of a pick stays held until the next round reads them all again; with
/// nothing pending, the pick that ends the round reads every item, so pick_stop names them all. Why: each
/// pick re-read every held item, so an 11-pick round spent 463 s picking (ar-11624). rc 1 when a pick ended
/// the pass.
pub fn round_picks(pass: &mut Pass) -> Result<i32, String> {
    // START_PENDING and PICK_ACCT_ROWS are the round's own: the bash's locals.
    let pending = std::mem::take(&mut pass.pace.start_pending);
    let rows = std::mem::take(&mut pass.pace.pick_acct_rows);
    let pending_acct = std::mem::replace(
        &mut pass.round.acct_pending,
        pass.round.launching_acct.clone(),
    );
    pass.round.picks.clear();
    pass.round.early.clear();
    let rc = picks_loop(pass);
    if rc.is_err() {
        abandon_early(pass);
    }
    pass.round.acct_pending = pending_acct; // CLAUDE_ACCT_PENDING is `local -x`: gone with the round
    pass.pace.start_pending = pending;
    pass.pace.pick_acct_rows = rows;
    rc
}

fn picks_loop(pass: &mut Pass) -> Result<i32, String> {
    let mut pool = pass.round.items.clone();
    loop {
        let (pending, launching) = (pass.pace.start_pending, pass.pace.launching_n);
        if let Some(rc) = pick_ready(pass, &pool, pending, launching)? {
            return Ok(rc);
        }
        let picked = pass.round.picked.clone();
        let slug = slug_of(&picked);
        let reserved = json::parse(pass.round.pick_reserved.trim())
            .map(|v| v.at("slug").text())
            .unwrap_or_default();
        pass.round.items = runnow::item_without(&pass.round.items, std::slice::from_ref(&slug))
            .into_iter()
            .cloned()
            .collect();
        pool = runnow::round_pool(&pool, &slug, &reserved)
            .into_iter()
            .cloned()
            .collect();
        // the pool behind this pick, which its model-lane ask reads ahead (lane_pick)
        pass.round.pool.clone_from(&pool);
        let before = pass.round.picks.len();
        if let Some(rc) = start_picked(pass, &picked)? {
            return Ok(rc);
        }
        if pass.round.picks.len() > before {
            launch_early(pass, before)?; // the next pick's reads no longer hold this launch back (ar-12890)
        }
    }
}

/// One pick's read before it starts: Some(rc) ends the round (the room is full, the gate or a yield stops it,
/// or no item can be picked), None means `picked` holds the item to start.
fn pick_ready(
    pass: &mut Pass,
    pool: &[Value],
    pending: i64,
    launching: i64,
) -> Result<Option<i32>, String> {
    let r = &pass.round;
    if r.items.is_empty() || (pool.is_empty() && pending != 0) || r.n + pending >= r.room {
        return Ok(Some(0));
    }
    if kick_yields(pass)? == 0 {
        pass.round.yielded = true; // the pass it yields to starts what fit (room_flush)
        room_flush(pass, 1)?;
        return Ok(Some(0));
    }
    // a fresh read: neither an earlier pick's nor the caller's (ACCT_ROWS='' PICK_ACCT_ROWS='' acct_rows)
    let kept = std::mem::take(&mut pass.pace.acct_rows);
    pass.pace.pick_acct_rows.clear();
    let fresh = acct_rows(pass);
    pass.pace.acct_rows = kept;
    pass.pace.pick_acct_rows = fresh;
    if pass.round.n + pending + launching > 0 {
        let why = gate(pass).unwrap_or_default();
        if !why.is_empty() {
            pass.round.gated = why;
            return Ok(Some(0));
        }
    }
    let from = (if pool.is_empty() {
        &pass.round.items
    } else {
        pool
    })
    .to_vec();
    if pick_item(pass, &from)? == 0 {
        return Ok(None);
    }
    // A pick that fails with launches pending launches them first: the next round picks against what they
    // freed or took (a serve's, beside its round's launches: cmd_kick's next round).
    if pending + launching > 0 {
        if pending == 0 {
            let why = &pass.round.pick_why;
            say(
                "fleet-dispatch",
                &format!("kick: {why} beside the {launching} launching, the next round reads it with them done"),
            );
        }
        return Ok(Some(0));
    }
    let again = lines(&from) != lines(&pass.round.items); // a pool's failed pick reads every item first
    let items = pass.round.items.clone();
    if !again || pick_item(pass, &items)? != 0 {
        pick_stop(pass)?;
        return Ok(Some(1));
    }
    Ok(None)
}

/// Prepare and book one picked item: Some(0) ends the round (a fault, not a hold), None goes on to the next pick.
fn start_picked(pass: &mut Pass, picked: &str) -> Result<Option<i32>, String> {
    let i = pass.round.picks.len();
    pass.round.picks.push(RoundPick::default());
    let rc = start_item_prep(pass, picked, i)?;
    if rc != 0 {
        pass.round.picks.truncate(i);
    }
    if rc == 3 {
        pass.round.usage = true;
        room_flush(pass, 1)?; // a fault, not a hold: what fit stays owed
        return Ok(Some(0));
    }
    if rc != 0 {
        return Ok(None);
    }
    let host = pass.round.picks[i].host.clone();
    pass.round.picks[i].it = picked.to_owned();
    start_units(pass, picked, &host, -1);
    let owed: i64 = pass.run.room_picks.parse().unwrap_or(0);
    pass.run.room_picks = (owed + 1).to_string(); // the room read's starts: what it owed (room_flush)
    pass.pace.start_pending += 1;
    let pick = &pass.round.picks[i];
    let line = format!("{}\t{}\n", pick.harness, pick.acct);
    pass.round.acct_pending += &line;
    Ok(None)
}

/// lib/queue.sh:170 `start_round_pick` -- one round of start_items: pick and prepare items in turn into its
/// picks until the room is full with those it started, reading the gate before each pick after the first. Each
/// pick takes its units at once, and until the round launches it counts as a start where every later pick of
/// the round looks (START_PENDING, CLAUDE_ACCT_PENDING), so a round starts no more on an account or a
/// source's max_live than one start after another did. Sets `gated` or `usage` when the gate or the account
/// read ends the round, `yielded` when a kick stops for a waiting pass; rc 1 when a pick ended the pass.
/// The round's picks share one read each of what no pick of it changes (PICK_SHARE, shared_read): a directory
/// the route ops read, and `Pace::pick_share` for the reads in this process.
pub(crate) fn start_round_pick(pass: &mut Pass) -> Result<i32, String> {
    let base = if pass.pace.scratch.is_empty() {
        std::env::temp_dir()
    } else {
        PathBuf::from(&pass.pace.scratch)
    };
    let dir = base.join(format!(
        "pick-share-{}-{}",
        std::process::id(),
        fleet_base::clock::since_epoch().as_nanos()
    ));
    // none made: each read runs live
    pass.round.pick_share = std::fs::create_dir_all(&dir).ok().map(|()| dir.clone());
    pass.pace.pick_share = pass.round.pick_share.is_some().then(HashMap::new);
    let rc = round_picks(pass);
    pass.pace.pick_share = None;
    if let Some(dir) = pass.round.pick_share.take() {
        let reads = std::fs::read_to_string(dir.join("acct-base.reads")).unwrap_or_default();
        pass.run.room_reads += &format!("{}\n", reads.trim_end_matches('\n'));
        let _ = std::fs::remove_dir_all(&dir);
    }
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_start_takes_its_units_and_a_failed_launch_gives_them_back() {
        let mut pass = Pass {
            fleet_host: "me".into(),
            ..Pass::default()
        };
        pass.pace.units_free = 4;
        let heavy = v(r#"{"slug":"a","weight":"heavy"}"#).to_json();
        start_units(&mut pass, &heavy, "", -1);
        assert_eq!((pass.pace.units_free, pass.host_taken["me"]), (2, 2));
        start_units(&mut pass, &heavy, "", 1);
        assert_eq!((pass.pace.units_free, pass.host_taken["me"]), (4, 0));
        // NEGATIVE CONTROL: a start on a worker takes the worker's units, never this runner's pace
        start_units(&mut pass, &heavy, "w", -1);
        assert_eq!((pass.pace.units_free, pass.host_taken["w"]), (4, 2));
    }

    /// A pick's room read counts the round's earlier picks and shares its one input read (ar-4935, ar-10060):
    /// the round's room read lost both when the bash entry's `local -x` went (P239d).
    #[test]
    fn a_rounds_room_read_carries_its_pending_picks_and_base() {
        let mut pass = Pass::default();
        assert_eq!(
            acct_env(&pass),
            vec![("CLAUDE_ACCT_PENDING", String::new())]
        );
        pass.round.acct_pending = "claude\t/acct/main\n".into();
        pass.round.pick_share = Some("/tmp/share".into());
        assert_eq!(
            acct_env(&pass),
            vec![
                ("CLAUDE_ACCT_PENDING", "claude\t/acct/main\n".into()),
                ("CLAUDE_ACCT_BASE", "/tmp/share/acct-base".into()),
            ]
        );
        let route = route_env(&pass);
        assert!(acct_env(&pass).iter().all(|kv| route.contains(kv)));
    }

    #[test]
    fn a_held_pass_falling_through_keeps_the_hold_for_the_board() {
        let mut pass = Pass::default();
        pass.round.held_falls_through = true;
        held_settle(&mut pass, "held").unwrap();
        assert_eq!(pass.run.queue_held, "held");
    }

    #[test]
    fn probed_workers_leave_out_this_machine() {
        let mut pass = Pass {
            fleet_host: "me".into(),
            ..Pass::default()
        };
        for h in ["me", "w2", "w1"] {
            pass.place.probe.insert(h.into(), "0.1 4".into());
        }
        assert_eq!(probed_workers(&mut pass).unwrap(), "w1\nw2");
        // NEGATIVE CONTROL: no probe is no worker
        pass.place.probe.clear();
        assert_eq!(probed_workers(&mut pass).unwrap(), "");
    }

    #[test]
    fn an_account_pick_set_aside_comes_back_whole() {
        let mut pass = Pass::default();
        pass.pace.acct_rows = "rows".into();
        pass.pace.acct_dir = "/d".into();
        pass.pace.acct_why = "why".into();
        pass.pace.acct_past_pace = true;
        pass.round.acct_rc = 1;
        let read = |p: &Pass| {
            let a = &p.pace;
            let words = [&a.acct_rows, &a.acct_dir, &a.acct_why].map(String::clone);
            (words, a.acct_past_pace, p.round.acct_rc)
        };
        let before = read(&pass);
        let kept = Acct::clear(&mut pass);
        assert_eq!(read(&pass), (Default::default(), false, 0));
        pass.pace.acct_dir = "/other".into();
        kept.restore(&mut pass);
        assert_eq!(read(&pass), before);
    }

    #[test]
    fn a_round_with_no_item_or_no_room_left_picks_nothing() {
        // A pick asks the machine and the accounts first, and this script answers neither.
        let _s = fleet_base::test_util::calls::Script::new();
        let item = v(r#"{"slug":"a"}"#);
        let pick = |items: usize, pool: usize, n: i64, pending: i64, room: i64| {
            let mut pass = Pass::default();
            pass.round.items = vec![item.clone(); items];
            (pass.round.n, pass.round.room) = (n, room);
            pick_ready(&mut pass, &vec![item.clone(); pool], pending, 0)
        };
        assert_eq!(pick(0, 1, 0, 0, 2), Ok(Some(0)));
        // A pool its launches emptied waits for them.
        assert_eq!(pick(1, 0, 0, 1, 9), Ok(Some(0)));
        // What started and what is launching both take room, up to the bound itself.
        assert_eq!(pick(1, 1, 1, 1, 2), Ok(Some(0)));
        assert_eq!(pick(1, 1, 2, 0, 2), Ok(Some(0)));
    }

    #[test]
    fn a_pick_cut_short_holds_the_round_and_names_the_read_that_failed() {
        let pick = |text: &str| {
            let mut pass = Pass {
                dry: true,
                ..Pass::default()
            };
            pick_records(&mut pass, text).unwrap()
        };
        let whole = ["0", "a", "b", "c", "1", "d"];
        assert_eq!(pick(&format!("pick\0{}", whole.join("\0"))), whole);
        // A skip's own words are its record's, never read as the pick's.
        let skip = "skip\0{\"slug\":\"x\"}\0room\0\0no room\0pick\0";
        assert_eq!(pick(&format!("{skip}{}", whole.join("\0"))), whole);
        for cut in ["", "pick\x000\0a"] {
            let got = pick(cut);
            assert_eq!(got[0], "1", "{cut:?}");
            assert_eq!(
                got[3],
                "held: store pick-item failed, so no item can be picked"
            );
        }
    }
}
