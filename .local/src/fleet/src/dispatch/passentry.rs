//! The entry's pass verbs, native (P238c of the switch-over, P295): fleet-dispatch's head runs its lease and forge
//! checks, then hands `run`, `kick`, `fill`, `headroom`, `route-settle` and `trainee-pool` to these ops with the
//! settings it set (lib/core.sh `pass_store`). `entry-run` is lib/core.sh main's run arm: cmd_run, then the tail
//! under the pass's lock (exits_pass, the adopt, the judge, the snapshots). A TERM the unit's RuntimeMaxSec sends
//! ends the pass at its next step mark and records how far it got (pass_stopped). P239 builds the Pass itself.
//!
//! Ops:
//!   entry-run-args -- <words>     run_args: rc 0 runs, 3 asked for --help, 2 an unknown flag (said); main prints usage.
//!   entry-run <settings> -- <words>        a pass and main's tail.
//!   entry-kick <settings>                  cmd_kick and its room line.
//!   entry-fill <settings> -- <words>       cmd_fill.
//!   entry-headroom <settings> --kept-min M -- <words>   the headroom readout (headroom.rs headroom).
//!   entry-route-settle -- <words>          route_settle, the words its suffix.
//!   entry-trainee-pool <settings> -- <words>  what the trainee floor draws from (trainee_pool.rs).
//!
//! <settings> are the reap's (reaploop.rs SETTINGS) and the rest of the head's: --state-file (FLEET_STATE_FILE),
//! --level, --headroom, --starved-min, --lane-cache, --lane-ttl, --ask-fresh-h, --cluster-projects, and the row
//! state's (switch.rs RowEnv): --row-state, --row-state-prev, --row-state-fail, --unowned-log, --gates,
//! --plan-rules, --human-rules.

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use super::op::{flags, Ops};
use super::pass::{self, mark, pass_steps_end, room_flush, said};
use super::restorepull::{self, words};
use super::switch::{Pass, RowEnv};
use super::{kickcycle, kickpace, kickwake, reaploop, sys};
use crate::call::{say, Call};
use crate::json::{self, Value};
use crate::signals;

const ENTRY_FLAGS: &[&str] = flags!(
    reaploop::SETTINGS,
    &[
        "--state-file",
        "--level",
        "--headroom",
        "--starved-min",
        "--lane-cache",
        "--lane-ttl",
        "--ask-fresh-h",
        "--cluster-projects",
        "--row-state",
        "--row-state-prev",
        "--row-state-fail",
        "--unowned-log",
        "--gates",
        "--plan-rules",
        "--human-rules",
    ],
);
const HEADROOM_FLAGS: &[&str] = flags!(ENTRY_FLAGS, &["--kept-min"]);

pub(crate) const OPS: &Ops = &[
    ("entry-run-args", &[], usize::MAX, |c| {
        // Help answers 3, never 1: a failed op (an Err, a missing binary) exits 1, which must not read as --help.
        pass::run_args(&mut Pass::default(), &words(c)).map(|rc| if rc == 1 { 3 } else { rc })
    }),
    ("entry-run", ENTRY_FLAGS, usize::MAX, run_op),
    ("entry-kick", ENTRY_FLAGS, 0, kick_op),
    ("entry-fill", ENTRY_FLAGS, usize::MAX, |c| {
        restorepull::cmd_fill(&mut entry_pass(c)?, &words(c))
    }),
    ("entry-headroom", HEADROOM_FLAGS, usize::MAX, headroom_op),
    ("entry-route-settle", &[], usize::MAX, |c| {
        let mut pass = Pass {
            dir: sys::dir(),
            ..Pass::default()
        };
        pass::route_settle(&mut pass, &format!(" {}", c.words.join(" ")))
    }),
    (
        "entry-trainee-pool",
        ENTRY_FLAGS,
        usize::MAX,
        trainee_pool_op,
    ),
];

/// The pass the head's settings give: the reap's, the pace's and the row state's.
fn entry_pass(c: &Call) -> Result<Pass, String> {
    let mut pass = reaploop::pass_of(c)?;
    let flag = |f| c.flag(f).unwrap_or_default().to_string();
    let p = &mut pass.pace;
    p.run_types = flag("--run-types");
    p.state_file = flag("--state-file");
    p.level = flag("--level");
    p.headroom = flag("--headroom");
    p.starved_min = flag("--starved-min");
    p.lane_cache = flag("--lane-cache");
    p.lane_ttl = flag("--lane-ttl");
    p.ask_fresh_h = flag("--ask-fresh-h");
    p.cluster_projects = flag("--cluster-projects");
    pass.row_env = RowEnv {
        row_state: flag("--row-state"),
        prev: flag("--row-state-prev"),
        fail: flag("--row-state-fail"),
        unowned_log: flag("--unowned-log"),
        gates: flag("--gates"),
        plan_rules: flag("--plan-rules"),
        human_rules: flag("--human-rules"),
    };
    Ok(pass)
}

/// `f` under a TERM catch: its rc, or 128 + the signal when one ended it at a step edge (`stopped` runs then, as
/// the bash's stop work did). A panic that is no stop is passed on.
fn guarded(
    pass: &mut Pass,
    f: impl FnOnce(&mut Pass) -> i32,
    stopped: impl FnOnce(&mut Pass, i32),
) -> i32 {
    signals::catch(&[signals::SIGTERM]);
    let ended = catch_unwind(AssertUnwindSafe(|| f(pass)));
    let signal = signals::caught();
    signals::ending();
    match (ended, signal) {
        (Err(p), _) if !p.is::<i32>() => resume_unwind(p),
        // A TERM after the last mark lands on a pass that finished and recorded its steps: no stop to record.
        (Ok(rc), _) => rc,
        (_, n) => {
            let rc = 128 + n.unwrap_or(signals::SIGTERM);
            stopped(pass, rc);
            rc
        }
    }
}

/// lib/core.sh main's run arm: the pass (cmd_run), then, on a real pass under its lock, the tail: the outside and
/// held marks, the exits, the adopt, the judge, the headroom and the snapshots; its steps line at the end.
fn run_op(c: &Call) -> Result<i32, String> {
    let mut pass = entry_pass(c)?;
    let rest: Vec<String> = c.words.clone();
    // The judge a pass runs never waits on a running one (the bash's `local JUDGE_NOWAIT=1`).
    std::env::set_var("JUDGE_NOWAIT", "1");
    Ok(guarded(
        &mut pass,
        |pass| run_pass(pass, &rest),
        |pass, rc| {
            said(pass::pass_stopped(pass, rc));
        },
    ))
}

fn run_pass(pass: &mut Pass, rest: &[String]) -> i32 {
    pass::pass_begin(pass);
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let rc = said(pass::cmd_run(pass, &rest));
    let rc = said(kickcycle::start_failed_end(pass, &rc.to_string()));
    said(room_flush(pass, rc));
    if matches!(
        crate::agentctl::unit::runners_held(false),
        crate::agentctl::unit::Hold::Held { .. }
    ) {
        said(pass_steps_end(pass, "", ""));
        return rc;
    }
    let ran = pass.run.times.clone();
    mark(pass, &format!("rest ({} started)", pass.run.started));
    let real = !pass.dry && pass.run.lock.is_some();
    if real {
        kickpace::outside_mark(pass);
        said(kickpace::held_mark(pass));
    }
    mark(pass, "holds");
    if real {
        said(pass::exits_pass(pass));
    }
    mark(pass, "route");
    let promote = !super::verbs::held("promote");
    if real && promote && adopt_due(pass) {
        let me = sys::own_tool();
        crate::ask::sys::run(
            &[&me, "adopt-prs"],
            &crate::ask::sys::Opt {
                mute: true,
                ..crate::ask::sys::Opt::default()
            },
        );
    }
    mark(pass, "adopt");
    let past = real && said(kickwake::beside_reopen(pass)) == 0;
    if real && promote {
        said(restorepull::promote_ready(pass));
        said(restorepull::judge_once(pass));
    }
    mark(pass, "judge");
    let held = if pass.dry {
        String::new()
    } else {
        headroom_held(pass)
    };
    if real {
        said(super::passreads::candidates_end_write(pass));
        said(super::passreads::hosts_end_write(pass));
        super::fill::fill_held_record(&pass.fresh_board.clone());
    }
    mark(pass, "headroom, candidates and hosts");
    if past {
        let _ = std::fs::remove_file(pass.dir.join(".beside-open"));
    }
    said(pass_steps_end(pass, &ran, &held));
    rc
}

/// The headroom the pass ends on, written beside the snapshot and pushed to every peer under the lock; its
/// held_by, compact, for the steps line ("null" when it has none), or nothing when it was not written.
fn headroom_held(pass: &mut Pass) -> String {
    const PUSH: &str = "agentctl/dispatch/headroom.json"; // mechanism: where every peer's stats reads it
    let push = if pass.run.lock.is_some() { PUSH } else { "" };
    let held_file = super::kickprep::pass_held_file();
    let args = ["--held", held_file.as_str(), "--push", push];
    match kickpace::headroom_ran(pass, "headroom-write", &args) {
        Ok(r) if r.rc == 0 => {}
        Ok(_) => return String::new(),
        Err(e) => {
            say(sys::TOOL, &e);
            return String::new();
        }
    }
    let text = std::fs::read_to_string(&pass.pace.headroom).unwrap_or_default();
    match json::parse(&text).map(|v| v.at("held_by").clone()) {
        Some(Value::Null) | None => "null".into(),
        Some(v) => v.to_json(),
    }
}

/// lib/adopt.sh `adopt_due`: a watch whose last run tripped since the last adopt-prs (`$DIR/adopt-prs`) asks for one.
fn adopt_due(pass: &Pass) -> bool {
    let r = sys::queue_read(&["store", "adopt-watches"]);
    let dir = sys::or_home("ADOPT_WATCH_DIR", ".local/state/watch-companion");
    r.ok()
        && watch_tripped(
            &r.out,
            std::path::Path::new(&dir),
            &pass.dir.join("adopt-prs"),
        )
}

/// One of `watches` reads TRIP in `dir` and probed (its `.lastrun`) since `stamp`, the last adoption: one
/// adoption a probe, so adopt-prs keeps to the watch's cadence with no timer of its own.
fn watch_tripped(watches: &str, dir: &std::path::Path, stamp: &std::path::Path) -> bool {
    let mtime = |p: std::path::PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let last = mtime(stamp.to_path_buf());
    watches.split_whitespace().any(|w| {
        let tripped = std::fs::read_to_string(dir.join(format!("{w}.state")))
            .is_ok_and(|s| s.trim() == "TRIP");
        let ran = mtime(dir.join(format!("{w}.lastrun")));
        tripped && ran.is_some() && (last.is_none() || ran > last)
    })
}

/// lib/core.sh main's kick arm: cmd_kick, then its room line; a stopped kick owes what fit (room_flush 143).
fn kick_op(c: &Call) -> Result<i32, String> {
    let mut pass = entry_pass(c)?;
    Ok(guarded(
        &mut pass,
        |pass| {
            let rc = said(kickwake::cmd_kick(pass));
            said(room_flush(pass, rc));
            rc
        },
        |pass, _| {
            said(room_flush(pass, 143));
        },
    ))
}

/// lib/core.sh main's headroom arm: `headroom --kept-min M -- <words>` over the pass's settings.
fn headroom_op(c: &Call) -> Result<i32, String> {
    let mut pass = entry_pass(c)?;
    let kept = c.flag("--kept-min").unwrap_or_default().to_string();
    let mut args = vec!["--kept-min", kept.as_str(), "--"];
    args.extend(words(c));
    let ran = kickpace::headroom_ran(&mut pass, "headroom", &args)?;
    crate::call::put(&ran.out);
    Ok(ran.rc)
}

/// lib/trainee.sh `cmd_trainee_pool` [--json]: what the trainee floor draws from, how many a trainee takes, how
/// many each refusal turns away, and per source its slots and each harness's next row (`store trainee-pool`). The
/// floor's gates go in: floor_gate's on the trainee's own resources (no trainee: lane shuts it), why each harness
/// is passed over (no lane sandbox, or `store ladder-open`), and each source a route holds.
fn trainee_pool_op(c: &Call) -> Result<i32, String> {
    let mut pass = entry_pass(c)?;
    kickcycle::trainee_load(&mut pass)?;
    let conf_text = crate::env_set("TRAINEE_CONF").unwrap_or_else(|| "{}".into());
    let conf = json::parse(&conf_text).unwrap_or(Value::Null);
    let runs = std::fs::read_to_string(sys::lane_log("DISPATCH_LANE_RUNS", "runs.jsonl"))
        .unwrap_or_default();
    let hs = super::trainee::harnesses(&conf, &runs);
    if pass::pass_queue(&mut pass)? != 0 {
        return Err(
            "trainee pool: the queue's runnable items could not be read, so no next pick shows"
                .into(),
        );
    }
    let queued = pass.run.next_queued.clone().unwrap_or_default();
    let passed = harnesses_passed(&mut pass, &hs)?;
    let rooms = kickpace::acct_rows(&pass);
    let has_trainee = !conf.at("candidates").items().is_empty();
    let floor_why = if has_trainee {
        pass.pace.trainee_gate = true;
        kickpace::floor_gate(&mut pass)?;
        pass.pace.floor_why.clone()
    } else {
        "lanes.yaml has no trainee: lane (model-lane trainee)".into()
    };
    let mut hold_args = vec!["trainee-route-holds"];
    hold_args.extend(hs.iter().map(String::as_str));
    let held = restorepull::store(&hold_args, "", &[]).out;
    super::switch::load_gates(&mut pass)?;
    let today = restorepull::walk_env(&mut pass)?;
    let frame = restorepull::frame(&mut pass, "", true);
    let input = format!("{frame}\x1d{queued}\x1d{rooms}");
    let pass_json = passed.to_json();
    let mut args = vec![
        "trainee-pool",
        "--today",
        today.as_str(),
        "--floor-why",
        floor_why.as_str(),
        "--held",
        held.trim(),
        "--pass",
        pass_json.as_str(),
        "--",
    ];
    args.extend(words(c));
    let routes = crate::env_set("TRIAGE_ROUTES").unwrap_or_default();
    let r = restorepull::store(&args, &input, &[("TRIAGE_ROUTES", &routes)]);
    crate::call::put(&r.out);
    Ok(r.code)
}

/// Why the trainee floor passes each harness over, `[{harness, why}]` (why null when it takes rows): no lane
/// sandbox, or `store ladder-open`'s refusal.
fn harnesses_passed(pass: &mut Pass, hs: &[String]) -> Result<Value, String> {
    let mut passed = Vec::new();
    for h in hs {
        let why = if super::kickprep::harness_sandbox(pass, h)?.is_empty() {
            Some(format!("{h} runs in no lane sandbox"))
        } else {
            let r = restorepull::store(&["ladder-open", h], "", &[]);
            (!r.ok()).then(|| r.out.trim_end_matches('\n').to_string())
        };
        let why = why.map_or(Value::Null, |w| json::text(&w));
        passed.push(Value::Obj(vec![
            ("harness".into(), json::text(h)),
            ("why".into(), why),
        ]));
    }
    Ok(Value::Arr(passed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn at(p: &std::path::Path, body: &str, t: SystemTime) {
        std::fs::write(p, body).unwrap();
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn a_tripped_watch_is_due_once_for_each_probe() {
        let s = crate::test_util::Scratch::new("adopt-due");
        let (dir, stamp) = (&s.0, s.0.join("adopt-prs"));
        let t0 = SystemTime::now() - Duration::from_secs(600);
        at(&dir.join("pr-stranded.state"), "OK\n", t0);
        at(&dir.join("pr-stranded.lastrun"), "", t0);
        at(&dir.join("pr-blocked.state"), "OK\n", t0);
        at(&dir.join("pr-blocked.lastrun"), "", t0);
        let watches = "pr-stranded pr-blocked";
        assert!(
            !watch_tripped(watches, dir, &stamp),
            "an OK watch is not due"
        );
        at(&dir.join("pr-blocked.state"), "TRIP\n", t0);
        assert!(
            watch_tripped(watches, dir, &stamp),
            "a TRIP with no adoption yet is due"
        );
        // Adopted since the probe: the same TRIP is not due again.
        at(&stamp, "", t0 + Duration::from_secs(60));
        assert!(!watch_tripped(watches, dir, &stamp));
        // A newer probe asks again.
        at(
            &dir.join("pr-blocked.lastrun"),
            "",
            t0 + Duration::from_secs(120),
        );
        assert!(watch_tripped(watches, dir, &stamp));
        // NEGATIVE CONTROLS: a tripped watch the store does not name, one that never probed
        assert!(!watch_tripped("pr-stranded", dir, &stamp));
        std::fs::remove_file(dir.join("pr-blocked.lastrun")).unwrap();
        assert!(!watch_tripped(watches, dir, &stamp));
    }
}
