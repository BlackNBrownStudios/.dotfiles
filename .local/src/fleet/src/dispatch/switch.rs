//! The shared base of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): the pass state the bash
//! kept in globals, and the small helpers more than one part calls. Each helper's implementer is the first part
//! (plan order P290, P231, P235, P237, P238, then P239) that calls it; the others call that part's commit on the
//! branch after `git pull --rebase`. P239 deletes the bash each stands for (lib/core.sh and the rest).

use crate::runtypes::RunTypes;
use fleet_base::json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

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
    /// Why each `<repo> <base>` a landing found red still holds its PRs, None once green, read once a reap (redhold.rs).
    pub red_base: HashMap<String, Option<String>>,
    /// The Claude sessions each worker runs, or the exit that could not tell, read once a reap (host_claudes).
    pub reap_claudes: HashMap<String, Result<Vec<String>, i32>>,
    /// $REAP_BY: AGENT_QUEUE_BY for the moves a reap makes (reap_move).
    pub reap_by: String,
    /// GATE_ST and GATE_WHY: each gate tag's state and why, read once a pass (load_gates).
    pub gate_st: HashMap<String, String>,
    pub gate_why: HashMap<String, String>,
    /// GATES_FAILED: why the gates could not be read, so no board row starts this pass.
    pub gates_failed: String,
    /// GATES_LOADED: load_gates ran this pass, so the next call reads nothing.
    pub gates_loaded: bool,
    /// HARNESSES: the harness map, a harness's launcher read from it (harness_launcher).
    pub harnesses: String,
    /// DISPATCH_RUN_TYPES, read when it passed its check (entry.rs reap_pass); None reads no run's witness.
    pub profiles: Option<RunTypes>,
    /// DISPATCH_PROC: where a run's process environment is read (process_run_live).
    pub proc_dir: PathBuf,
    /// PARKED_DIR: claude-acct's park ledgers (park_ledger).
    pub parked_dir: PathBuf,
    /// PANES: the pane records, live and lost, restore reads (restoring).
    pub panes: PathBuf,
    /// hosts.rs `PANEL_SECS`: the bound on asking a worker for its Claudes (host_item_gone).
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
    /// FRESH_BOARD: the board read of origin, once a process (P235 fill_op).
    pub fresh_board: String,
    /// FRESH_QUEUE: whether the agent store held origin when a reap first asked, once a reap (reaploop.rs stores_fresh).
    pub fresh_queue: Option<bool>,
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
    /// The round tails still running beside this pass (roundtail.rs).
    pub tails: super::roundtail::Tails,
    /// PR_SNAP: the reap's prefetched PR line for each ref (reap_prs), dropped once read (pr_snap_line).
    pub pr_snap: HashMap<String, String>,
    /// REAP_SNAP: `agent-queue list --json --state active` as the reap read it, None until read (live_validate, session_reused).
    pub reap_snap: Option<String>,
    /// REAP_PAUSED: the reap is settling under a pause, so no hand start relaunches a requeued item (restart_human_item).
    pub reap_paused: bool,
    /// REAP_WATCH_BUSY: seconds a close waits for the Sentinel lock once one found it busy; None is REAP_WATCH_WAIT_S.
    pub reap_watch_busy: Option<i64>,
    /// The kick group's state (P237d, kickwake.rs): the kick's round and wake, a yield, the pass's wake loop.
    pub kick: super::kickwake::Kick,
    /// The row-state settings the entry set, which row_state_read hands its store op (P238c, passentry.rs).
    pub row_env: RowEnv,
}

/// ROW_STATE, ROW_STATE_PREV, ROW_STATE_FAIL, UNOWNED_LOG, DISPATCH_GATES, DISPATCH_PLAN_RULES and
/// DISPATCH_HUMAN_RULES as fleet-dispatch's head sets them: rowstate.rs reads each from its env.
#[derive(Default)]
pub struct RowEnv {
    pub row_state: String,
    pub prev: String,
    pub fail: String,
    pub unowned_log: String,
    pub gates: String,
    pub plan_rules: String,
    pub human_rules: String,
}

impl RowEnv {
    /// Each setting as its env name, an unset one left out so the op's own read of it says so.
    pub fn pairs(&self) -> Vec<(&'static str, &str)> {
        [
            ("ROW_STATE", &self.row_state),
            ("ROW_STATE_PREV", &self.prev),
            ("ROW_STATE_FAIL", &self.fail),
            ("UNOWNED_LOG", &self.unowned_log),
            ("DISPATCH_GATES", &self.gates),
            ("DISPATCH_PLAN_RULES", &self.plan_rules),
            ("DISPATCH_HUMAN_RULES", &self.human_rules),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k, v.as_str()))
        .collect()
    }
}

/// lib/row-facts.sh:22 `load_gates`: the gate states once a pass (walkload::gates), each gate tag's state and why in
/// GATE_ST and GATE_WHY and the whole answer in GATES_OUT. A read that failed is GATES_FAILED, said once, and then no
/// board row starts this pass. Called by P231, P235, P237, P238.
pub fn load_gates(pass: &mut Pass) -> Result<i32, String> {
    if pass.gates_loaded {
        return Ok(0);
    }
    pass.gates_loaded = true;
    pass.gate_st.clear();
    pass.gate_why.clear();
    match super::walkload::hold().and_then(|h| super::walkload::gates(&h)) {
        Err(fail) => {
            fleet_base::call::say(
                super::sys::TOOL,
                &format!("{fail}, so no board row starts this pass"),
            );
            export_gates_failed(&fail);
            pass.gates_failed = fail;
            pass.gates_out.clear();
        }
        Ok(g) => {
            for l in &g.lines {
                let mut f = l.split('\x1f');
                let (t, s, w) = (
                    f.next().unwrap_or(""),
                    f.next().unwrap_or(""),
                    f.next().unwrap_or(""),
                );
                if !t.is_empty() {
                    pass.gate_st.insert(t.to_string(), s.to_string());
                    pass.gate_why.insert(t.to_string(), w.to_string());
                }
            }
            export_gates_failed("");
            pass.gates_failed.clear();
            pass.gates_out = format!("{}\x1e{}", g.scopes, g.lines.join("\n"));
        }
    }
    Ok(0)
}

/// GATES_FAILED exported (fleet_base::exported), as the bash exported it: the store walk and suggest children, the stalled read
/// and take-approved read it there, so a failed gates read keeps every board row from starting. Empty clears it.
pub(super) fn export_gates_failed(why: &str) {
    if why.is_empty() {
        fleet_base::exported::unset("GATES_FAILED");
    } else {
        fleet_base::exported::set("GATES_FAILED", why);
    }
}

/// lib/core.sh:110 `dispatch_event`: this runner's start, reap, requeue or rerun on the chain log. `rest` is
/// the action, the project, the text and then `--flag value` pairs; the event names itself as its writer.
pub fn dispatch_event(_pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    let [action, project, text, flags @ ..] = rest else {
        return Err("dispatch_event: an action, a project and a text".into());
    };
    let mut pairs: Vec<(&str, &str)> = flags
        .chunks(2)
        .filter_map(|p| Some((p[0], *p.get(1)?)))
        .collect();
    let id = row_id(&pairs, |slug| {
        super::sys::queue_read(&["show", slug, "--json"]).out
    });
    if let Some(id) = &id {
        pairs.push(("--id", id));
    }
    pairs.push(("--by", super::sys::TOOL));
    crate::queue::itemevent::chain_event("dispatch", action, project, text, &pairs);
    Ok(0)
}

/// chain_event_row (ar-10586): the `--id` of the board row an event's `--item` works (adopt.rs row_key), so a
/// ledger naming only the row id matches it; None when the caller named its own `--id`, or the item works no row.
fn row_id(pairs: &[(&str, &str)], show: impl Fn(&str) -> String) -> Option<String> {
    if pairs.iter().any(|(k, _)| *k == "--id") {
        return None;
    }
    let (_, slug) = pairs.iter().find(|(k, _)| *k == "--item")?;
    let key = crate::queue::items::row_key(&fleet_base::json::parse(&show(slug))?);
    Some(key).filter(|k| !k.is_empty())
}

/// lib/core.sh:303 `item_state`: the item's queue state, from the json when the caller already read it
/// (ar-9667), else from the queue; empty when there is none.
pub fn item_state(_pass: &mut Pass, slug: &str, item: Option<&Value>) -> Result<String, String> {
    Ok(match item {
        Some(it) => super::key_text(it, "state"),
        None => super::sys::item_state(slug),
    })
}

/// lib/core.sh:312 `reap_item`: the item as the reap's active snapshot read it, else as the queue has it now.
pub fn reap_item(pass: &mut Pass, slug: &str) -> Result<Value, String> {
    if let Some(it) = pass.reap_item.get(slug).filter(|it| !it.is_null()) {
        return Ok(it.clone());
    }
    Ok(super::sys::show(slug).unwrap_or(Value::Null))
}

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

#[cfg(test)]
mod tests {
    use super::{export_gates_failed, row_id};

    #[test]
    fn a_failed_gates_read_reaches_the_reads_that_check_the_env() {
        export_gates_failed("gates unreadable");
        assert_eq!(
            crate::env_set("GATES_FAILED").as_deref(),
            Some("gates unreadable")
        );
        // NEGATIVE CONTROL: a later good read clears it, so the next pass starts rows again
        export_gates_failed("");
        assert_eq!(crate::env_set("GATES_FAILED"), None);
    }

    fn show(slug: &str) -> String {
        match slug {
            "fix-x" => r#"{"slug":"fix-x","row":"agent-runtime:ar-77"}"#,
            "fix-b" => r#"{"slug":"fix-b","from":"board:game:gm-5"}"#,
            _ => r#"{"slug":"loose","from":"item:other"}"#,
        }
        .to_string()
    }

    #[test]
    fn a_dispatch_event_names_the_row_its_item_works_and_keeps_a_callers_own_id() {
        assert_eq!(
            row_id(&[("--item", "fix-x"), ("--why", "origin=run")], show).as_deref(),
            Some("ar-77")
        );
        assert_eq!(
            row_id(&[("--item", "fix-b")], show).as_deref(),
            Some("gm-5")
        );
        // NEGATIVE CONTROL: a caller's own --id is kept, never doubled; an item with no row and no --item name none
        assert_eq!(row_id(&[("--item", "fix-x"), ("--id", "ar-9")], show), None);
        assert_eq!(row_id(&[("--item", "loose")], show), None);
        assert_eq!(row_id(&[("--why", "x")], show), None);
        assert_eq!(row_id(&[("--item", "fix-x")], |_| "not json".into()), None);
    }

    #[test]
    fn a_row_state_setting_reaches_the_op_by_its_own_name_and_an_unset_one_is_left_out() {
        let env = super::RowEnv {
            row_state: "state".into(),
            prev: "prev".into(),
            fail: "fail".into(),
            unowned_log: "log".into(),
            gates: "gates".into(),
            plan_rules: "plan".into(),
            human_rules: String::new(),
        };
        assert_eq!(
            env.pairs(),
            [
                ("ROW_STATE", "state"),
                ("ROW_STATE_PREV", "prev"),
                ("ROW_STATE_FAIL", "fail"),
                ("UNOWNED_LOG", "log"),
                ("DISPATCH_GATES", "gates"),
                ("DISPATCH_PLAN_RULES", "plan"),
            ]
        );
        assert!(super::RowEnv::default().pairs().is_empty());
    }
}
