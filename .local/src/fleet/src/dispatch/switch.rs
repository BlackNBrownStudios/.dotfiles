//! The shared base of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): the pass state the bash
//! kept in globals, and the small helpers more than one part calls. Each helper's implementer is the first part
//! (plan order P290, P231, P235, P237, P238, then P239) that calls it; the others call that part's commit on the
//! branch after `git pull --rebase`. P239 deletes the bash each stands for (lib/core.sh and the rest).

use crate::json::Value;
use crate::runtypes::RunTypes;
use std::collections::HashMap;
use std::path::PathBuf;

/// One part's signature, its body a `todo!` naming the part until it ports the bash. The arguments are
/// underscored so the stub is warning-free; the part drops the underscore as it uses one. The doc line
/// above an invocation is an attribute the macro hands to the function.
macro_rules! stub {
    ($(#[$meta:meta])* $part:literal $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty) => {
        $(#[$meta])*
        #[allow(clippy::too_many_arguments, reason = "a stub carries the bash function its part ports")]
        pub fn $name($($arg: $ty),*) -> $ret {
            todo!(concat!($part, " ", stringify!($name)))
        }
    };
}
pub(crate) use stub;

/// What one pass or reap holds between its steps: the bash's globals, passed in so a part never reads
/// a global of another. A part adds the field it needs in its own commit.
#[derive(Default)]
pub struct Pass {
    /// $DIR, the pass's state directory (lib/core.sh).
    pub dir: PathBuf,
    /// $DRY=1: a dry run, which writes nothing.
    pub dry: bool,
    /// $FLEET_HOST: this machine's name when it is a worker, else empty.
    pub fleet_host: String,
    /// REAP_ITEM: each item's `agent-queue show --json`, read once a reap (reap_item).
    pub reap_item: HashMap<String, Value>,
    /// REAP_HOST: each host's host-lost answer, read once a reap (host_lost).
    pub reap_host: HashMap<String, String>,
    /// $REAP_BY: AGENT_QUEUE_BY for the moves a reap makes (reap_move).
    pub reap_by: String,
    /// GATE_ST and GATE_WHY: each gate tag's state and why, read once a pass (load_gates).
    pub gate_st: HashMap<String, String>,
    pub gate_why: HashMap<String, String>,
    /// GATES_FAILED: why the gates could not be read, so no board row starts this pass.
    pub gates_failed: String,
    /// HARNESSES: the harness map, a harness's launcher read from it (harness_launcher).
    pub harnesses: String,
    /// DISPATCH_RUN_TYPES, read when it passed its check (run_types_ok); None reads no run's witness.
    pub profiles: Option<RunTypes>,
    /// DISPATCH_PROC: where a run's process environment is read (process_run_live).
    pub proc_dir: PathBuf,
    /// PARKED_DIR: claude-acct's park ledgers (park_ledger).
    pub parked_dir: PathBuf,
    /// PANES: the pane records, live and lost, restore reads (restoring).
    pub panes: PathBuf,
    /// _FH_PANEL_SECS: the bound on asking a worker for its Claudes (host_item_gone).
    pub panel_secs: String,
    /// DISPATCH_REAP_GRACE and DISPATCH_REAP_CONFIRM, in seconds; None is the compiled constant.
    pub reap_grace: Option<i64>,
    pub reap_confirm: Option<i64>,
    /// REAP_PANEL: agent-panel's Claude rows, read once a reap (claude_gone); None until read.
    pub reap_panel: Option<Vec<Value>>,
    /// REAP_LOST: what the lost pane records hold, read once a reap (restoring); None until read.
    pub reap_lost: Option<Vec<String>>,
    /// SESSION_SNAP: session_live's answer for each worker session a pass asked, `<host>|<server>|<session>`.
    pub session_snap: HashMap<String, i32>,
    /// HOST_ROOM and HOST_TAKEN: each placed machine's room, "<slots> <young> <share %> <sessions> <why>", and
    /// the run units this pass's starts there took since (lib/hosts.sh; host_free).
    pub host_room: HashMap<String, String>,
    pub host_taken: HashMap<String, i64>,
    /// The pace settings and the pass state lib/pace.sh kept in globals (P237, kickcycle.rs).
    pub pace: super::kickcycle::Pace,
    /// lib/pass.sh's pass state: its outcome, step marks and room line (P238, `pass::Run`).
    pub run: super::pass::Run,
    /// GATES_OUT: the gates answer as `store gates` gave it, the frame's first part for a walk or a fill (load_gates).
    pub gates_out: String,
    /// POOL_IDLE: `repo TAB pool` per repo whose CI runs on an idle pool, read once a pass (P235 pool_idle).
    pub pool_idle: Option<String>,
    /// RESTORE_OWED: the conversations a walk left for a wake batch (P235 restore_world).
    pub restore_owed: Vec<String>,
    /// RESTORE_WALKED: each lost record this walk read (P235 restore_world).
    pub restore_walked: Vec<PathBuf>,
    /// WAKE_REFUSED: why the wake budget refused once; every take after it in this process is refused too (lib/core.sh wake_take).
    pub wake_refused: String,
    /// FILLED, FILL_HELD, FLOOR_SHORT and FILL_DRAINED: what the last fill that ran left (P235 fill_op).
    pub filled: String,
    pub fill_held: String,
    pub floor_short: String,
    pub fill_drained: String,
    /// JUDGE_RC and JUDGE_WHY: the last judge that ran (P235 fill_op).
    pub judge_rc: String,
    pub judge_why: String,
    /// FRESH_BOARD: the board read of origin, once a process (P235 fill_op).
    pub fresh_board: String,
    /// STARTED: what this pass started, which promote_ready reads.
    pub started: String,
    /// NEXT_QUEUED is unset when rows were queued: true once a fill moved the queue (P235 fill_op).
    pub queue_moved: bool,
    /// PROMOTED and EPIC_TOOK: the item the last promote queued and what an epic row took (P235 promote).
    pub promoted: String,
    pub epic_took: String,
    /// The callers' locals promote reads as flags: START_NOW, PROMOTE_RESTART, PROMOTE_HAND, PROMOTE_TYPE, GATE_CLEAR.
    pub start_now: bool,
    pub promote_restart: bool,
    pub promote_hand: bool,
    pub promote_type: String,
    pub gate_clear: String,
    /// The round of picks and the machine table place_store hands the ops (P237b, kickround.rs).
    pub round: super::kickcycle::Round,
    pub place: super::kickcycle::Place,
}

stub! {
/// lib/core.sh:110 `dispatch_event`; implemented by P290; called by P290, P238.
"P290" dispatch_event(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/core.sh:303 `item_state`; implemented by P290; called by P290, P231, P237.
"P290" item_state(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:312 `reap_item`; implemented by P290; called by P290, P231.
"P290" reap_item(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:45 `with_roster`; implemented by P290; called by P290, P231, P237.
"P290" with_roster(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/row-facts.sh:22 `load_gates`; implemented by P231; called by P231, P235, P237, P238.
"P231" load_gates(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:254 `rows`; implemented by P231; called by P231, P235, P237, P238.
"P231" rows(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:203 `start_session`; implemented by P235; called by P235, P237.
"P235" start_session(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:47 `walk_env`; implemented by P235; called by P235, P238.
"P235" walk_env(_pass: &mut Pass) -> Result<String, String> }

/// lib/hosts.sh:70 `host_free`; implemented by P237; called by P237, P238: the run units free on a placed
/// machine, its room's slots less what this pass's starts there took since. A machine with no room read has 0.
pub fn host_free(pass: &Pass, host: &str) -> i64 {
    let slots = pass
        .host_room
        .get(host)
        .and_then(|r| r.split(' ').next())
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    slots - pass.host_taken.get(host).copied().unwrap_or(0)
}

stub! {
/// lib/core.sh:460 `runnable`; implemented by P237; called by P237, P238.
"P237" runnable(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/adopt.sh:109 `unpark_pr_waits`; implemented by P237; called by P237, P238.
"P237" unpark_pr_waits(_pass: &mut Pass) -> Result<i32, String> }
