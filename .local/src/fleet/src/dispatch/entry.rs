//! The verbs the bash entry ran (P239 of the fleet-dispatch switch-over, P295): each after [`head`], the old entry's
//! conf and tier-3 checks (exit 78) and the defaults it exported for the ops it runs (`dispatch_conf_load`,
//! `load_tier3_policy`, row-facts.sh `walk_env`). P239a moved `reap`, `pull-after`, `restore` and `route-settle`;
//! P239b `run`, `kick`, `fill`, `headroom` and `trainee-pool`, which build their [`Pass`] from the head's settings
//! ([`entry_pass`]); P239c the board and machine reads (`candidates`, `suggest`, `sprint-stalled`,
//! `requested-stalled`, `row-state`, `starved`, `hosts --live`: boardreads.rs) and a hand `start`.

use super::adopt::{forge_ready, lease_check, lease_held};
use super::switch::{Pass, RowEnv};
use super::{boardreads, hop, pass, passentry, restorepull, sys};
use crate::dispatch_conf::{Conf, EX_CONFIG};
use crate::runtypes::{check::check, RunTypes};
use fleet_base::call::say;
use std::env::{set_var, var_os};
use std::ffi::OsStr;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::PathBuf;
use std::time::Instant;

/// DISPATCH_CONF_KEYS: the tuning a dispatching verb needs, each set by the environment, a live `dispatch.*`
/// setting or a conf line. The code holds no default for any: a silent one would run a different fleet.
const CONF_KEYS: &[&str] = &[
    "DISPATCH_PROFILES",
    "DISPATCH_MAX_LOAD",
    "DISPATCH_HOST_MEM_MIN_PCT",
    "DISPATCH_SLICE_BURST_MIB",
    "DISPATCH_YOUNG_SESSION_MIB",
    "DISPATCH_FIX_TRIES",
    "DISPATCH_CLEANUP_PROJECTS",
    "DISPATCH_PLAN_RULES",
];

/// The conf keys the ops read from the environment (walk_env); the rest they read through dispatch_conf.rs.
const EXPORTED: &[&str] = &[
    "DISPATCH_PROFILES",
    "DISPATCH_CLEANUP_PROJECTS",
    "DISPATCH_FIX_TRIES",
];

/// The registries the head names for `agent-core settings` and the ops, each a conf path.
const REGISTRIES: &[(&str, &str)] = &[
    ("DISPATCH_WORKERS", ".config/fleet-dispatch/workers.json"),
    ("DISPATCH_KINDS", ".config/fleet-dispatch/kinds.json"),
    ("DISPATCH_CLASSES", ".config/fleet-dispatch/classes.json"),
];

/// UNATTENDED_TIER_CEILING: tier 3 (CI, gates, runners, build and deploy, harness, tooling) never gets a merging
/// session from a worker, whatever workers.json says: the human's decision of 2026-10-27, after a dispatched session
/// spent 50 minutes on a `ci:` row. Raising it is a conversation, not a config edit. Tier 3 runs unattended only
/// through the red-fix gate (policy.md "Tier"), which agent-land enforces; the ceiling holds board fill (picks,
/// workers, walk facts), not the harness.
const TIER_CEILING: &str = "2"; // mechanism: the human's ruling, not a tuning

/// DISPATCH_HUMAN_RULES's default: the policy rules whose skip puts an agent row on the decision sheet when the judge
/// names a capabilities.md key, else reads shaping (skip_move).
const HUMAN_RULES: &str = "needs-person money prod-write compliance personal design";

/// What the head read that a verb's pass needs: MAX_LOAD scaled by the machine level, WAKE_SETTLE_MIN and the conf's
/// DISPATCH_PLAN_RULES.
pub(super) struct Head {
    max_load: String,
    wake_settle_min: String,
    plan_rules: String,
}

/// `k` set for this process and its children when the environment has none: a value already there wins (the
/// runner, the tests).
fn default_env(k: &str, v: impl AsRef<OsStr>) {
    if var_os(k).is_none() {
        set_var(k, v);
    }
}

/// The head a dispatching verb runs first, before any lease or forge check: Err is the line to say, exit 78
/// ([`refused`]). A worker's verb (`restore --here`) runs none: a worker carries no private overlay.
pub(super) fn head() -> Result<Head, String> {
    default_env("DISPATCH_CONF", Conf::path());
    for (k, rel) in REGISTRIES {
        default_env(k, sys::or_home(k, rel));
    }
    let conf = Conf::load()?;
    let missing: Vec<&str> = CONF_KEYS
        .iter()
        .copied()
        .filter(|k| conf.get(k).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{} does not set {} (each a bare KEY=VALUE line, no trailing comment); that conf is the one home of the dispatch tuning and the code holds no default",
            Conf::path().display(),
            missing.join(" ")
        ));
    }
    for k in EXPORTED {
        if let Some(v) = conf.get(k) {
            default_env(k, v);
        }
    }
    // The project pages' #dispatch/off tags, unless the environment sets it: the same setting from another home.
    if var_os("DISPATCH_OFF_PROJECTS").is_none() {
        set_var("DISPATCH_OFF_PROJECTS", crate::switches::off_list()?);
    }
    // The settle window is how far back the load gate counts starts: an empty one would count every start.
    let wake_settle_min = conf.wake_settle_min()?;
    if wake_settle_min.is_empty() || !wake_settle_min.bytes().all(|b| b.is_ascii_digit()) {
        return Err("pace.WAKE_SETTLE_MIN is not a whole number of minutes (settings get pace.WAKE_SETTLE_MIN)".into());
    }
    let max_load = conf.max_load()?;
    tier3()?;
    if crate::env_set("DISPATCH_HUMAN_RULES").is_none() {
        set_var("DISPATCH_HUMAN_RULES", HUMAN_RULES);
    }
    default_env("LAB_STAGES", crate::stage_check::ladder_text());
    // The runners hold (agentctl unit.rs runners_held, run_paused) reads through the stage hold's agent-hold, as the
    // bash entry's RUNNERS_HOLD_BIN=${STAGE_HOLD_BIN:-agent-hold} did: unset, it read the checkout's own (P239d).
    default_env("RUNNERS_HOLD_BIN", crate::stage_hold::hold_bin());
    set_var("VERDICTS", sys::dir().join("verdicts.jsonl"));
    set_var("UNATTENDED_TIER_CEILING", TIER_CEILING);
    // Every registry lookup reads dispatch's map, a child's forge lookup too (au-33).
    let map = sys::map_path();
    set_var("DISPATCH_PROJECT_MAP", &map);
    set_var("PROJECT_MAP_FILE", &map);
    Ok(Head {
        max_load,
        wake_settle_min,
        plan_rules: conf.need("DISPATCH_PLAN_RULES")?,
    })
}

/// load_tier3_policy: DISPATCH_T3_SKIP, DISPATCH_T3_OBSERVER and DISPATCH_CLEANUP_NOT, each the environment's when
/// not empty, else classes.json `tier3`'s. All three must be set: an empty pattern matches every row.
fn tier3() -> Result<(), String> {
    let classes = sys::or_home("DISPATCH_CLASSES", ".config/fleet-dispatch/classes.json");
    let keys = [
        ("DISPATCH_T3_SKIP", "skip"),
        ("DISPATCH_T3_OBSERVER", "observer"),
        ("DISPATCH_CLEANUP_NOT", "cleanup_not"),
    ];
    let empty = |k: &str| crate::env_set(k).is_none();
    if keys.iter().any(|(k, _)| empty(k)) {
        let read = std::fs::read_to_string(&classes).ok();
        let v = read
            .as_deref()
            .and_then(fleet_base::json::parse)
            .unwrap_or_default();
        for (k, field) in keys {
            if empty(k) {
                set_var(k, super::key_text(v.at("tier3"), field));
            }
        }
    }
    if keys.iter().any(|(k, _)| empty(k)) {
        return Err(format!(
            "tier3 skip, observer and cleanup_not are not all set in {classes}"
        ));
    }
    Ok(())
}

/// A head that refused: its line said, exit 78.
fn refused(why: &str) -> i32 {
    say(sys::TOOL, why);
    EX_CONFIG
}

/// The reap's pass, the settings lib/settle.sh passed it: each the environment's when set, else its default.
fn reap_pass(head: &Head) -> Result<Pass, String> {
    let env = |k: &str, d: &str| crate::env_set(k).unwrap_or_else(|| d.to_string());
    let secs = |k: &str| {
        crate::env_set(k)
            .map(|v| {
                v.trim()
                    .parse()
                    .map_err(|_| format!("reap: {k} {v} is not whole seconds"))
            })
            .transpose()
    };
    // A run-type file that fails its check reads no run's witness, and says why.
    let run_types = sys::run_types();
    let faults = check(&run_types);
    for f in &faults {
        eprintln!("run-types: {f}");
    }
    let mut pass = Pass {
        dir: sys::dir(),
        fleet_host: crate::hosts::this_host(),
        harnesses: sys::harnesses(),
        proc_dir: env("DISPATCH_PROC", "/proc").into(),
        parked_dir: crate::env_set("PARKED_DIR").map_or_else(
            || agent_core::store::env_dir("CLAUDE_ACCT_PARKED_DIR", "parked"),
            PathBuf::from,
        ),
        panes: sys::dir().join("panes"),
        panel_secs: crate::hosts::panel_secs(),
        reap_grace: secs("DISPATCH_REAP_GRACE")?,
        reap_confirm: secs("DISPATCH_REAP_CONFIRM")?,
        profiles: if faults.is_empty() {
            Some(RunTypes::load(&run_types)?)
        } else {
            None
        },
        ..Pass::default()
    };
    let p = &mut pass.pace;
    (p.max_load, p.wake_settle_min) = (head.max_load.clone(), head.wake_settle_min.clone());
    p.loadavg = env("DISPATCH_LOADAVG", "/proc/loadavg");
    p.proc_stat = env("DISPATCH_PROC_STAT", "/proc/stat");
    p.cpus_allowed = env("DISPATCH_CPUS_ALLOWED", "");
    p.cpu_samples = sys::or_home("DISPATCH_CPU_SAMPLES", ".cache/fleet-dispatch/cpu-samples");
    p.notes_ingest = sys::or_home("DISPATCH_NOTES_INGEST", ".local/state/notes/ingest.jsonl");
    p.run_types = run_types;
    Ok(pass)
}

/// `fleet-dispatch reap`: one reap at a time under $DIR/.reap (reaploop.rs cmd_reap). Off the lease holder it runs
/// there (holder_hop), never twice: a deploy step on the tools host failed on it (after-deploy-7260).
pub fn reap_verb(args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    if let Err((said, rc)) = lease_held("reap") {
        say(sys::TOOL, &said);
        return if rc == 1 && crate::env_set("FLEET_DISPATCH_HOP").is_none() {
            hop::holder_hop("reap", args)
        } else {
            1
        };
    }
    if let Err((said, _)) = forge_ready("reap") {
        say(sys::TOOL, &said);
        return 1;
    }
    let mut pass = match reap_pass(&head) {
        Ok(p) => p,
        Err(e) => {
            say(sys::TOOL, &e);
            return 1;
        }
    };
    pass.reap_by = super::stats::REAP_BY.into();
    pass.run.begun = Some(Instant::now());
    pass::reap(&mut pass)
}

/// `fleet-dispatch pull-after ID [--queue-only]` (restorepull.rs cmd_pull_after), on the lease holder alone.
pub fn pull_after_verb(args: &[String]) -> i32 {
    if let Err(e) = head() {
        return refused(&e);
    }
    if let Err((said, _)) = lease_held("pull-after").and_then(|()| forge_ready("pull-after")) {
        say(sys::TOOL, &said);
        return 1;
    }
    pass::said(restorepull::cmd_pull_after(
        &mut Pass::default(),
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    ))
}

/// `fleet-dispatch restore [--server S] [--dry-run] [--here] [--defer]` (restorepull.rs cmd_restore). A worker's
/// `restore --here` loads no conf.
pub fn restore_verb(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("--here") {
        if let Err(e) = head() {
            return refused(&e);
        }
    }
    pass::said(restorepull::cmd_restore(
        &mut Pass::default(),
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    ))
}

/// `fleet-dispatch route-settle <words>`: routerows.rs's settle move (pass.rs route_settle), the words its suffix.
pub fn route_settle_verb(args: &[String]) -> i32 {
    if let Err(e) = head() {
        return refused(&e);
    }
    let mut pass = Pass {
        dir: sys::dir(),
        ..Pass::default()
    };
    pass::said(pass::route_settle(
        &mut pass,
        &format!(" {}", args.join(" ")),
    ))
}

/// The scratch dir of this command and the ssh-wedged-host dir of its worker calls, each removed when the command
/// ends however it does (a TERM ends a pass at a step edge, so this drops); the scratch dir a SIGKILL left is swept
/// by the next command (lib/scratch.sh's rule).
struct Guards {
    scratch: PathBuf,
    wedged: Option<String>,
}

impl Guards {
    const PREFIX: &'static str = "fleet-dispatch.";

    fn open() -> Guards {
        let tmp = PathBuf::from(crate::var_or("TMPDIR", "/tmp"));
        // Only a dir this user owns is swept or used: a guessed name made by another user is left alone.
        let me = std::fs::metadata("/proc/self").map_or(u32::MAX, |m| m.uid());
        for e in std::fs::read_dir(&tmp).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let gone = name
                .strip_prefix(Self::PREFIX)
                .and_then(|pid| pid.parse::<u32>().ok())
                .is_some_and(|pid| !std::path::Path::new(&format!("/proc/{pid}")).exists())
                && e.metadata().is_ok_and(|m| m.is_dir() && m.uid() == me);
            if gone {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let scratch = tmp.join(format!("{}{}", Self::PREFIX, std::process::id()));
        if std::fs::symlink_metadata(&scratch).is_ok_and(|m| m.uid() == me && m.is_dir()) {
            let _ = std::fs::remove_dir_all(&scratch);
        }
        // No scratch made (or one another user holds): each read runs live, as the bash entry's `SCRATCH=''` did.
        let made = std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&scratch)
            .is_ok();
        Guards {
            scratch: if made { scratch } else { PathBuf::new() },
            wedged: None,
        }
    }

    /// fleet_ssh_bound: every worker call of this process and its children ends by FLEET_SSH_DEADLINE (each unless
    /// the caller set it), so a wedged worker reads as one that did not answer instead of holding the pass.
    fn bound_ssh(&mut self) {
        default_env(
            "FLEET_SSH_DEADLINE",
            (crate::dispatch_constants::WORKER_PULL_SECS + 30).to_string(),
        );
        if crate::env_set("FLEET_SSH_WEDGED_DIR").is_none() {
            self.wedged = super::record::wedged_dir();
            if let Some(d) = &self.wedged {
                set_var("FLEET_SSH_WEDGED_DIR", d);
            }
        }
    }
}

impl Drop for Guards {
    fn drop(&mut self) {
        if !self.scratch.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.scratch);
        }
        if let Some(d) = &self.wedged {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

/// The pass a pass verb works on: the reap's, the pace's and the row state's, each setting the head set or its
/// default (the old bash entry globals).
fn entry_pass(head: &Head, guards: &Guards) -> Result<Pass, String> {
    let mut pass = reap_pass(head)?;
    let konst = |k: &str| crate::dispatch_constants::output(Some(k));
    let state = sys::state();
    let dir = sys::dir().display().to_string();
    let p = &mut pass.pace;
    p.scratch = guards.scratch.display().to_string();
    // SAFETY: the entry runs on one thread before any read starts; fill/promote/judge and the ladder read SCRATCH.
    unsafe { std::env::set_var("SCRATCH", &p.scratch) };
    p.state_file = agent_core::paths::state_dir("FLEET_STATE_FILE", "fleet/state.json")
        .display()
        .to_string();
    p.level = agent_core::machine_mode::level();
    p.headroom = format!("{dir}/headroom.json");
    p.starved_min = konst("DISPATCH_STARVED_MIN")?;
    p.lane_cache = format!("{dir}/lane-cache");
    p.lane_ttl = konst("LANE_FALLBACK_TTL")?;
    p.ask_fresh_h = konst("DISPATCH_ASK_FRESH_H")?;
    p.cluster_projects = konst("DISPATCH_CLUSTER_PROJECTS")?;
    let row_state = format!("{state}/row-state.json");
    pass.row_env = RowEnv {
        prev: format!("{state}/row-state.prev.json"),
        fail: format!("{state}/row-state.fail.json"),
        row_state,
        unowned_log: format!("{dir}/unowned.jsonl"),
        gates: sys::or_home("DISPATCH_GATES", ".config/fleet-dispatch/gates.tsv"),
        plan_rules: head.plan_rules.clone(),
        human_rules: crate::env_set("DISPATCH_HUMAN_RULES").unwrap_or_default(),
    };
    Ok(pass)
}

/// lease_guard then forge_ready, for a verb that starts sessions: `take` the lease (a run pass or a kick does) or
/// only read it. Err is the rc main returned: a lease held elsewhere is no fault on a take (0), a lease no remote
/// can answer is (1).
fn lease_gate(verb: &str, take: bool) -> Result<(), i32> {
    let sub = if take { "fleet-dispatch" } else { "held" };
    if let Err((said, rc)) = lease_check(verb, sub) {
        say(sys::TOOL, &said);
        return Err(if take { i32::from(rc == 2) } else { 1 });
    }
    if let Err((said, _)) = forge_ready(verb) {
        say(sys::TOOL, &said);
        return Err(1);
    }
    Ok(())
}

/// The pass of `head` for a verb, or the rc after saying why not.
fn pass_or_say(head: &Head, guards: &Guards) -> Result<Pass, i32> {
    entry_pass(head, guards).map_err(|e| {
        say(sys::TOOL, &e);
        1
    })
}

/// A verb's own failure said, its rc.
fn failed(r: Result<i32, String>) -> i32 {
    r.unwrap_or_else(|e| {
        say(sys::TOOL, &e);
        1
    })
}

/// fleet-dispatch's usage: each verb and what it answers.
const DISPATCH_USAGE: &str = include_str!("usage.txt");

/// The lines of the usage a bad call gets: the verbs a session runs most, the rest is `--help`'s.
const USAGE_SHORT: usize = 19; // mechanism: where usage.txt's common verbs end

/// The usage: all of it on stdout for `--help` (rc 0), its first lines on stderr with rc 2 for a bad call.
pub(super) fn usage(bad: bool) -> i32 {
    if bad {
        let short: Vec<&str> = DISPATCH_USAGE.lines().take(USAGE_SHORT).collect();
        eprintln!("{}", short.join("\n"));
        2
    } else {
        fleet_base::call::put(DISPATCH_USAGE);
        0
    }
}

/// `fleet-dispatch run [--dry-run]`: one pass (passentry.rs run). Its flags are read before the lease, so `--help`
/// answers on any machine; a lease held by another machine is no fault (rc 0).
pub fn run_verb(args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match pass::run_args(&mut Pass::default(), &words) {
        Ok(0) => {}
        Ok(1) => return usage(false),
        Ok(_) => return usage(true),
        Err(e) => {
            say(sys::TOOL, &e);
            return 1;
        }
    }
    let mut guards = Guards::open();
    guards.bound_ssh();
    if let Err(rc) = lease_gate("run", true) {
        return rc;
    }
    match pass_or_say(&head, &guards) {
        Ok(pass) => passentry::run(pass, &words),
        Err(rc) => rc,
    }
}

/// `fleet-dispatch kick`: the fast path an event runs (passentry.rs kick).
pub fn kick_verb(_args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    let mut guards = Guards::open();
    guards.bound_ssh();
    if let Err(rc) = lease_gate("kick", true) {
        return rc;
    }
    match pass_or_say(&head, &guards) {
        Ok(pass) => passentry::kick(pass),
        Err(rc) => rc,
    }
}

/// `fleet-dispatch fill [--dry-run] [--json] [--wake]` (restorepull.rs cmd_fill), on the lease holder alone.
pub fn fill_verb(args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    let guards = Guards::open();
    if let Err(rc) = lease_gate("fill", false) {
        return rc;
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match pass_or_say(&head, &guards) {
        Ok(mut pass) => failed(restorepull::cmd_fill(&mut pass, &words)),
        Err(rc) => rc,
    }
}

/// `fleet-dispatch headroom [--json] [--live]`: answered on the lease holder, one hop away elsewhere (hop.rs).
pub fn headroom_verb(args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    if !hop::reads_here() {
        return hop::holder_hop("headroom", args);
    }
    let guards = Guards::open();
    let kept =
        crate::env_set("DISPATCH_KEPT_MIN").unwrap_or_else(|| super::hosts::KEPT_MIN.to_string());
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match pass_or_say(&head, &guards) {
        Ok(pass) => failed(passentry::headroom(pass, &kept, &words)),
        Err(rc) => rc,
    }
}

/// `fleet-dispatch trainee-pool [--json]`: what the trainee floor draws from (passentry.rs trainee_pool).
pub fn trainee_pool_verb(args: &[String]) -> i32 {
    read_verb(Read::default(), args, |pass, words| {
        passentry::trainee_pool(std::mem::take(pass), words)
    })
}

/// Where a read verb answers and what bounds it.
#[derive(Default, Clone, Copy)]
struct Read {
    /// Its numbers are the lease holder's: answered there, one hop away (hop.rs), unless read here.
    hop: Option<&'static str>,
    /// It calls the workers, each call bounded (fleet_ssh_bound).
    bound: bool,
}

/// A read verb: the head, its ssh bound, the hop to the lease holder when its numbers are there, then `body` on the entry pass.
fn read_verb(
    read: Read,
    args: &[String],
    body: fn(&mut Pass, &[&str]) -> Result<i32, String>,
) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    // The bound goes first: the hop to the holder is a worker call, ended by FLEET_SSH_DEADLINE too.
    let mut guards = Guards::open();
    if read.bound {
        guards.bound_ssh();
    }
    if let Some(verb) = read.hop {
        if !hop::reads_here() {
            return hop::holder_hop(verb, args);
        }
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match pass_or_say(&head, &guards) {
        Ok(mut pass) => failed(body(&mut pass, &words)),
        Err(rc) => rc,
    }
}

/// `fleet-dispatch candidates`: the open rows a worker takes that no verdict holds (boardreads.rs).
pub fn candidates_verb(args: &[String]) -> i32 {
    read_verb(Read::default(), args, boardreads::candidates)
}

/// `fleet-dispatch suggest [--json] [--write]`: the Candidates list, or its snapshot (boardreads.rs).
pub fn suggest_verb(args: &[String]) -> i32 {
    read_verb(Read::default(), args, boardreads::suggest)
}

/// `fleet-dispatch sprint-stalled` (boardreads.rs).
pub fn sprint_stalled_verb(args: &[String]) -> i32 {
    read_verb(Read::default(), args, boardreads::sprint_stalled)
}

/// `fleet-dispatch requested-stalled` (boardreads.rs).
pub fn requested_stalled_verb(args: &[String]) -> i32 {
    read_verb(Read::default(), args, boardreads::requested_stalled)
}

/// `fleet-dispatch row-state --dry-run [--json]`, answered on the lease holder (boardreads.rs).
pub fn row_state_verb(args: &[String]) -> i32 {
    let read = Read {
        hop: Some("row-state"),
        ..Read::default()
    };
    read_verb(read, args, boardreads::row_state)
}

/// `fleet-dispatch starved`, answered on the lease holder (boardreads.rs).
pub fn starved_verb(args: &[String]) -> i32 {
    let read = Read {
        hop: Some("starved"),
        ..Read::default()
    };
    read_verb(read, args, boardreads::starved)
}

/// `fleet-dispatch hosts` read now (hosts.rs verb sends a call its snapshot cannot answer here): answered on the
/// lease holder, each worker call bounded (boardreads.rs hosts_live).
pub fn hosts_live_verb(args: &[String]) -> i32 {
    let read = Read {
        hop: Some("hosts"),
        bound: true,
    };
    read_verb(read, args, boardreads::hosts_live)
}

/// `fleet-dispatch start <words>`: a session started by hand, on the lease holder alone, which it only reads
/// (boardreads.rs start).
pub fn start_verb(args: &[String]) -> i32 {
    let head = match head() {
        Ok(h) => h,
        Err(e) => return refused(&e),
    };
    if let Err(rc) = lease_gate("start", false) {
        return rc;
    }
    let guards = Guards::open();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match pass_or_say(&head, &guards) {
        Ok(mut pass) => failed(boardreads::start(&mut pass, &words)),
        Err(rc) => rc,
    }
}
