//! The P290 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/settle.sh (the settle half), own_first_open from lib/adopt.sh.
//!
//! Each `pub fn` is the bash function of the same name, its arguments the bash's positional ones, its
//! answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`), and what the
//! bash kept in globals read from the reap's [`Pass`]. The session witnesses reap_once judges a run by
//! are ported; a `stub!` is a function still to port. A thin store-op wrapper another part calls is not
//! here: its Rust twin is the op's own function (the call map in the plan lists them).
//!
//! Until P231 ports reap_once, the bash reap asks each witness through its op here, the reap's
//! settings as flags (settle.sh witness_store), and P239 deletes the ops once no bash calls them:
//! claude-gone SERVER SESSION AGENT STARTED SIDS < agent-panel rows   exit 0: the item's Claude is gone (settle.sh claude_gone)
//! process-gone SLUG AGENT STARTED                    exit 0: its process run is gone (settle.sh process_gone)
//! run-label AGENT                                    the agent's run type, capitalised, for a log line (settle.sh run_label)
//! reap-confirm SLUG [WHAT]                           exit 0 when a reap DISPATCH_REAP_CONFIRM ago also missed it; else mark this miss (settle.sh)
//! reap-seen SLUG                                     clear the item's miss mark (settle.sh)
//! restoring SERVER SESSION SID                       exit 0 while a lost pane record still holds the session (settle.sh)
//! host-item-gone SLUG HOST SESSION SIDS STARTED AGENT   exit 0 when a worker's item settles: the worker lost, or its Claude gone twice (settle.sh)
//! host-session-live SLUG SESSION SERVER [HOST]       exit 1 only on evidence the tmux session is gone; a live one on a worker is marked (settle.sh)
//! Their flags (WITNESS): --profiles ok when the run-type file passed its check, --run-types F, --harnesses F,
//! --proc D, --parked D, --panes D, --grace S, --confirm S, --secs S (_FH_PANEL_SECS), --me (FLEET_HOST),
//! --host H with --answer A (its host_lost answer), --snap LINES (SESSION_SNAP, `<host>|<server>|<session> <rc>`).

use super::closers::process_holds;
use super::hostlive;
use super::ladder::harness_launcher;
use super::live::park_ledger as ledger_of;
use super::lost::lost_held;
use super::op::{text_out, verdict, Ops};
use super::switch::{stub, Pass};
use super::sys;
use crate::call::Call;
use crate::clock;
use crate::dispatch_constants::{
    DISPATCH_ORPHAN_HOURS, DISPATCH_REAP_CONFIRM, DISPATCH_REAP_GRACE,
};
use crate::json::{self, Value};
use crate::runtypes::RunTypes;
use agent_core::live;
use std::path::PathBuf;

stub! {
/// lib/settle.sh:79 `ask_show`; called by P231 (repose_ask, settle_answered_gates).
"P290" ask_show(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/settle.sh:614 `fleet_paused`; called by P239 (land_gate).
"P290" fleet_paused(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/settle.sh:76 `open_asks`; called by P239 (epic_gaps_live).
"P290" open_asks(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/settle.sh:192 `reap_move`; called by P239 (partial_validate_held).
"P290" reap_move(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/settle.sh:26 `reap_settle`; called by P231 (reap_once).
"P290" reap_settle(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str, _why: &str, _at: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:186 `reap_unstuck`; called by P239 (peer_ahead).
"P290" reap_unstuck(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:302 `settle_row`; called by P231 (reap_done_rows).
"P290" settle_row(_pass: &mut Pass, _arg1: &str, _it: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:635 `settle_sessionless`; called by P231 (reap_once).
"P290" settle_sessionless(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/adopt.sh:40 `headless_land`; taken over from P239's adopt.sh, which only P290 calls (merged_handoff).
"P290" headless_land(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:53 `item_end`; taken over from P239's core.sh, which only P290 calls (settle_item).
"P290" item_end(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:339 `note_add`; taken over from P239's core.sh, which only P290 calls (settle_item, settle_partial).
"P290" note_add(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:348 `note_head`; taken over from P239's core.sh, which only P290 calls (settle_partial).
"P290" note_head(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/adopt.sh:26 `own_parked_pr`; taken over from P239's adopt.sh, which only P290 calls (own_first_open).
"P290" own_parked_pr(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str, _arg6: &str, _arg7: &str, _arg8: &str) -> Result<i32, String> }

stub! {
/// lib/adopt.sh:169 `partial_validate_held`; taken over from P239's adopt.sh, which only P290 calls (settle_partial).
"P290" partial_validate_held(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str) -> Result<i32, String> }

stub! {
/// lib/adopt.sh:219 `partial_void`; taken over from P239's adopt.sh, which only P290 calls (settle_item).
"P290" partial_void(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:227 `peer_ahead`; taken over from P239's hosts.sh, which only P290 calls (reap_settle, settle_closed).
"P290" peer_ahead(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/adopt.sh:16 `pr_snap_line`; taken over from P239's adopt.sh, which only P290 calls (own_first_open, settle_item).
"P290" pr_snap_line(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

/// The reap settings every witness op takes, which [`pass_of`] reads into a [`Pass`].
const WITNESS: &[&str] = &[
    "--profiles",
    "--run-types",
    "--harnesses",
    "--proc",
    "--parked",
    "--panes",
    "--grace",
    "--confirm",
    "--secs",
    "--me",
    "--host",
    "--answer",
    "--snap",
];

pub(crate) const OPS: &Ops = &[
    ("claude-gone", WITNESS, 5, |c| {
        let mut pass = pass_of(c)?;
        pass.reap_panel = Some(claude_rows(&c.stdin_text()?));
        let w = |i| c.words.get(i).map_or("", String::as_str);
        claude_gone(&mut pass, w(0), w(1), w(2), w(3), w(4))
    }),
    ("process-gone", WITNESS, 3, |c| {
        let w = |i| c.words.get(i).map_or("", String::as_str);
        process_gone(&mut pass_of(c)?, c.word(0, "the item's slug")?, w(1), w(2))
    }),
    ("run-label", WITNESS, 1, |c| {
        let agent = c.words.first().map_or("", String::as_str);
        Ok(text_out(&run_label(&mut pass_of(c)?, agent)?))
    }),
    ("reap-confirm", WITNESS, 2, |c| {
        let what = c.words.get(1).map_or("", String::as_str);
        reap_confirm(&mut pass_of(c)?, c.word(0, "the item's slug")?, what)
    }),
    ("reap-seen", WITNESS, 1, |c| {
        reap_seen(&mut pass_of(c)?, c.word(0, "the item's slug")?)
    }),
    ("restoring", WITNESS, 3, |c| {
        let w = |i| c.words.get(i).map_or("", String::as_str);
        restoring(&mut pass_of(c)?, w(0), w(1), w(2))
    }),
    ("host-item-gone", WITNESS, 6, |c| {
        let w = |i| c.words.get(i).map_or("", String::as_str);
        let (slug, host) = (c.word(0, "the item's slug")?, c.word(1, "the worker")?);
        host_item_gone(&mut pass_of(c)?, slug, host, w(2), w(3), w(4), w(5))
    }),
    ("host-session-live", WITNESS, 4, |c| {
        let w = |i| c.words.get(i).map_or("", String::as_str);
        host_session_live(
            &mut pass_of(c)?,
            c.word(0, "the item's slug")?,
            w(1),
            w(2),
            w(3),
        )
    }),
];

/// The reap's [`Pass`] as a witness op's flags give it: the bash reap's globals, for one call.
fn pass_of(c: &Call) -> Result<Pass, String> {
    let flag = |f| c.flag(f).unwrap_or_default();
    let secs = |f: &str| match c.flag(f) {
        None | Some("") => Ok(None),
        Some(v) => v
            .parse()
            .map(Some)
            .map_err(|_| format!("{}: {f} {v} is not whole seconds", c.op)),
    };
    let mut pass = Pass {
        dir: sys::dir(),
        fleet_host: flag("--me").to_string(),
        harnesses: flag("--harnesses").to_string(),
        proc_dir: PathBuf::from(flag("--proc")),
        parked_dir: PathBuf::from(flag("--parked")),
        panes: PathBuf::from(flag("--panes")),
        panel_secs: flag("--secs").to_string(),
        reap_grace: secs("--grace")?,
        reap_confirm: secs("--confirm")?,
        ..Pass::default()
    };
    if flag("--profiles") == "ok" {
        pass.profiles = Some(RunTypes::load(flag("--run-types"))?);
    }
    if let Some(host) = c.flag("--host").filter(|h| !h.is_empty()) {
        pass.reap_host
            .insert(host.to_string(), flag("--answer").to_string());
    }
    pass.session_snap = snap(flag("--snap"));
    Ok(pass)
}

/// SESSION_SNAP from its lines, `<host>|<server>|<session> <rc>`.
fn snap(text: &str) -> std::collections::HashMap<String, i32> {
    text.lines()
        .filter_map(|l| {
            let (key, rc) = l.rsplit_once(' ')?;
            Some((key.to_string(), rc.trim().parse().ok()?))
        })
        .collect()
}

/// claude_rows: the `agent-panel list --json` lines that are Claude conversations (an old line has no
/// harness). The witnesses treat a row as a Claude's pane or session; the other harnesses' rows are not that.
fn claude_rows(text: &str) -> Vec<Value> {
    json::values(text)
        .into_iter()
        .filter(|r| match r.at("harness") {
            h if h.truthy() => h.as_str() == Some("claude"),
            _ => true,
        })
        .collect()
}

/// REAP_PANEL: agent-panel's Claude rows, read on the reap's first ask. A read that fails, a gap
/// (exit 3) included, lists nobody, which no witness reads as gone.
fn panel(pass: &mut Pass) -> &[Value] {
    pass.reap_panel.get_or_insert_with(|| {
        let r = sys::read(&["agent-panel", "list", "--json"], None);
        if r.code == 0 {
            claude_rows(&r.out)
        } else {
            Vec::new()
        }
    })
}

/// Whether a row of the panel is the item's: by one of its Claude session ids when it records any, else
/// by its tmux target (`<server>/<session>`, the row's pane suffix `:<window.pane>` cut).
fn on_panel(rows: &[Value], server: &str, sess: &str, sids: &str) -> bool {
    let ids: Vec<&str> = sids.split_whitespace().collect();
    let target = format!("{server}/{sess}");
    rows.iter().any(|r| {
        if !ids.is_empty() {
            let s = r.at("session_id").as_str().unwrap_or_default();
            return !s.is_empty() && ids.contains(&s);
        }
        let t = r.at("target").as_str().unwrap_or_default();
        let t = match t.rfind(':') {
            Some(i) if !t[i + 1..].contains('/') => &t[..i],
            _ => t,
        };
        target != "/" && t == target
    })
}

/// past_reap_grace: an item started at least DISPATCH_REAP_GRACE seconds ago, or that records no start
/// (a requeued item: a start read as today's midnight left it unreaped for the grace after midnight,
/// fleet_dispatch_reap_partial.bats red at 00:02 UTC). A start that is no time is not past it.
fn past_reap_grace(pass: &Pass, started: &str) -> bool {
    if started.is_empty() {
        return true;
    }
    let grace = pass.reap_grace.unwrap_or(DISPATCH_REAP_GRACE);
    clock::epoch_of(started).is_some_and(|t| clock::now() - t >= grace)
}

/// park_lapsed: a budget park (why=budget, fleet-shepherd's checkpoint) older than
/// DISPATCH_ORPHAN_HOURS. Every other park has an owner that resumes it (pr by fleet-dispatch, human
/// and park by a person's own unpark), but a budget park waits for an unpark by name after one page,
/// so an unanswered one held its item running with no Claude for good: ar-5774 from 2026-11-25 05:35
/// until the human requeued it by hand on 11-30 (ar-7078). Lapsed, its Claude reads as gone and the
/// item settles as any ended run does, which a fresh session then takes over on its own item budget.
fn park_lapsed(ledger: &str, now: i64) -> bool {
    let value = |k| super::ledgers::ledger_value(ledger, k).unwrap_or_default();
    let at = value("parked");
    value("why") == "budget"
        && !at.is_empty()
        && at.bytes().all(|b| b.is_ascii_digit())
        && at
            .parse::<i64>()
            .is_ok_and(|at| now - at >= DISPATCH_ORPHAN_HOURS * 3600)
}

/// run_liveness: the witness a run of this agent is judged gone by, its run type's `liveness` (panel,
/// process, none); none for an agent no profile takes or a profile file that failed its check, so no
/// run is reaped on a witness. An item with no agent is the default run type's.
fn run_liveness(pass: &Pass, agent: &str) -> String {
    let Some(rt) = &pass.profiles else {
        return "none".into();
    };
    rt.liveness(agent, &launcher(pass, agent))
}

fn launcher(pass: &Pass, agent: &str) -> String {
    match agent {
        "" => String::new(),
        a => harness_launcher(&pass.harnesses, a),
    }
}

/// panel_lists: this agent's sessions are on the panel by Claude session id, its run type's liveness
/// `panel` (Claude, and a harness claude-lazer launches). Another agent's `sessions:` ids (a codex
/// thread) are on the panel too, but as that harness's rows, which claude_rows drops.
fn panel_lists(pass: &Pass, agent: &str) -> bool {
    run_liveness(pass, agent) == "panel"
}

/// process_run_live: a process matching the run type's `process_match` (codex: `agent-codex run` or
/// `resume`) has AGENT_QUEUE_ITEM=<slug> in its environment. A profile file that failed its check, or a
/// read that fails, cannot tell, and cannot-tell is live.
fn process_run_live(pass: &Pass, slug: &str, agent: &str) -> bool {
    let Some(rt) = &pass.profiles else {
        return true;
    };
    rt.process_match(agent, &launcher(pass, agent))
        .is_some_and(|pat| process_holds(slug, &pat, &pass.proc_dir))
}

/// lib/settle.sh `claude_gone`; called by P231 (reap_once). Exit 0 when agent-panel says the item's
/// Claude has exited while its tmux session lives on (or, for a hub item, when none of the Claude
/// sessions that worked it is live). A tmux session alone is not a session: a shell left after claude
/// exits keeps it, and an item in a hub window has none of its own. Exit 1 (keep the item) when it
/// cannot tell: an agent that is not Claude (a Codex thread; a harness claude-lazer launches is a
/// Claude), a parked pane (park_ledger: its claude exited on purpose; a budget park only until
/// park_lapsed), an item started in the last DISPATCH_REAP_GRACE seconds (its claude may still be
/// booting), or a panel it cannot read or that lists nobody. An item that records its session ids is
/// alive only while one of them is on the panel; the tmux session counts only for one that records
/// none: worktree lanes are recycled, and a new Claude in an old item's lane is not its session
/// (2026-11-07 ar-255, ar-487). A recorded Claude whose process still runs (claude_pid_live) is alive
/// whatever the panel lists. The panel is read once a reap, so its verdict is one witness: reap settles
/// on it only when the reap before also missed (reap_confirm).
pub fn claude_gone(
    pass: &mut Pass,
    server: &str,
    sess: &str,
    agent: &str,
    started: &str,
    sids: &str,
) -> Result<i32, String> {
    if !panel_lists(pass, agent) {
        return Ok(1);
    }
    if !sess.is_empty() {
        if let Some(ledger) = ledger_of(&pass.parked_dir, sess, sids) {
            let text = std::fs::read_to_string(&ledger).unwrap_or_default();
            if !park_lapsed(&text, clock::now()) {
                return Ok(1);
            }
            sys::logline(&format!("budget park {} lapsed ({DISPATCH_ORPHAN_HOURS}h): its Claude reads as gone; an unpark of it would resume a second Claude on the item", ledger.display()));
        }
    } else if sids.trim().is_empty() {
        return Ok(1);
    }
    if !past_reap_grace(pass, started) {
        return Ok(1);
    }
    let rows = panel(pass);
    if rows.is_empty() || on_panel(rows, server, sess, sids) {
        return Ok(1);
    }
    if sids.trim().is_empty() {
        return Ok(0);
    }
    Ok(1 - claude_pid_live(pass, sids)?)
}

/// lib/core.sh `claude_pid_live`; called by claude_gone. Exit 0 when a Claude process recorded for one
/// of those ids is alive (agent-core's live registry), 1 when none is; a registry that will not read is
/// live, and said on stderr.
pub fn claude_pid_live(_pass: &mut Pass, sids: &str) -> Result<i32, String> {
    let ids: Vec<&str> = sids.split_whitespace().collect();
    Ok(match live::rows() {
        Ok(rows) => i32::from(!live::alive(&rows, &ids)),
        Err(e) => {
            eprintln!(
                "claude_pid_live: agent-core's live registry will not read ({e}), read as live"
            );
            0
        }
    })
}

/// lib/core.sh `park_ledger`; called by claude_gone. The claude-acct park ledger that names the tmux
/// session (live.rs park_ledger), its path; empty for none.
pub fn park_ledger(pass: &mut Pass, sess: &str, sids: &str) -> Result<String, String> {
    Ok(ledger_of(&pass.parked_dir, sess, sids)
        .map(|p| p.display().to_string())
        .unwrap_or_default())
}

/// lib/core.sh `harness_profiled`; called by run_label. The harness name a run-type profile lists for
/// `h`: itself, else its launcher (a map entry like lazer-reserve is profiled by claude-lazer's).
pub fn harness_profiled(pass: &mut Pass, h: &str) -> Result<String, String> {
    let rt = pass
        .profiles
        .as_ref()
        .ok_or("harness_profiled: the run-type profiles failed their check")?;
    let launcher = launcher(pass, h);
    let found = [h, launcher.as_str()]
        .into_iter()
        .find(|c| rt.harness_type(c).is_some())
        .map(str::to_string);
    found.ok_or_else(|| format!("harness_profiled: no run type takes {h}"))
}

/// lib/settle.sh `run_label`; called by P231 (reap_once). The agent's run type, capitalised, for a
/// line of the log ("Codex"); empty when no profile takes it.
pub fn run_label(pass: &mut Pass, agent: &str) -> Result<String, String> {
    let h = harness_profiled(pass, agent).unwrap_or_else(|_| agent.to_string());
    let Some(name) = pass
        .profiles
        .as_ref()
        .and_then(|rt| rt.harness_type_name(&h))
    else {
        return Ok(String::new());
    };
    let mut c = name.chars();
    Ok(c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default())
}

/// lib/settle.sh `process_gone`; called by P231 (reap_once). Exit 0 when the item's run type is
/// watched by its process (liveness `process`: codex), it started past DISPATCH_REAP_GRACE ago, and
/// its run is no longer live (process_run_live). The tmux session is no witness for such an item: wt
/// recycles worktree lanes, so a Claude item can take the same session name, and the Claude rows of
/// the panel never hold the run (ar-1087). Like claude_gone it is one witness, and reap settles on it
/// only when the reap before also read it gone (reap_confirm).
pub fn process_gone(
    pass: &mut Pass,
    slug: &str,
    agent: &str,
    started: &str,
) -> Result<i32, String> {
    let gone = run_liveness(pass, agent) == "process"
        && past_reap_grace(pass, started)
        && !process_run_live(pass, slug, agent);
    Ok(verdict(gone))
}

fn miss_file(pass: &Pass, slug: &str) -> PathBuf {
    pass.dir.join("reap-miss").join(slug)
}

/// lib/settle.sh `reap_confirm`; called by P231 (reap_once). Exit 0 when an earlier reap, at least
/// DISPATCH_REAP_CONFIRM seconds before, also read the item as gone; else record this miss and exit 1.
/// One agent-panel read is not a witness: on 2026-11-07 (ar-900) a panel at 78% CPU under load 33 left
/// a live session out, and reap failed an urgent item whose re-read a minute later listed it. A reap
/// that does not read the item gone clears its mark (reap_seen), so only consecutive misses count. The
/// mark stays once confirmed, so an item settle_item leaves active (waiting on its open PR) stays gone;
/// it goes when the item closes, and cmd_reap prunes the marks of slugs no longer active. A mark that
/// holds no epoch is no earlier miss: this one is recorded over it.
pub fn reap_confirm(pass: &mut Pass, slug: &str, what: &str) -> Result<i32, String> {
    let f = miss_file(pass, slug);
    let confirm = pass.reap_confirm.unwrap_or(DISPATCH_REAP_CONFIRM);
    let now = clock::now();
    let first = std::fs::read_to_string(&f).ok();
    if let Some(first) = first.as_deref().and_then(|t| t.trim().parse::<i64>().ok()) {
        return Ok(verdict(now - first >= confirm));
    }
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&f, format!("{now}\n"));
    let what = match what {
        "" => "Claude is not on agent-panel",
        w => w,
    };
    sys::logline(&format!("reap: queue item {slug}'s {what}; a reap {confirm}s or more from now settles it if it still is not"));
    Ok(1)
}

/// lib/settle.sh `reap_seen`; called by P231 (reap_once). A reap read the item live: its miss mark goes.
pub fn reap_seen(pass: &mut Pass, slug: &str) -> Result<i32, String> {
    let _ = std::fs::remove_file(miss_file(pass, slug));
    Ok(0)
}

/// lib/settle.sh `restoring`; called by P231 (reap_once). Exit 0 when a lost pane record still holds
/// that Claude session, or, for an item that records none, a conversation in that tmux session:
/// restore has not reopened it yet. A record that will not read holds every session of its server,
/// since cannot-tell is live. The records are read once a reap. Why by the Claude first, the rule
/// claude_gone keeps for a live item: wt recycles lane names, so a record nobody restored held every
/// later item that ran and ended in one of its lanes; razer's lab record pinned 31 such items in
/// running for a day (2026-12-06, ar-7853). Only the item's newest Claude counts (reap_once passes it
/// alone): an item dispatch restarted after the death owns a later Claude, so its earlier one on the
/// record is not its session; any-of pinned 4 such items on razer for 15h (2026-12-08).
pub fn restoring(pass: &mut Pass, server: &str, sess: &str, sid: &str) -> Result<i32, String> {
    let panes = pass.panes.clone();
    let lost = pass.reap_lost.get_or_insert_with(|| lost_held(&panes));
    let whole = format!("{server}/*");
    let holds = |want: &str| lost.iter().any(|l| l == want);
    let held = if !sid.trim().is_empty() {
        holds(&whole) || sid.split_whitespace().any(|s| holds(&format!("sid:{s}")))
    } else {
        !sess.is_empty() && (holds(&whole) || holds(&format!("{server}/{sess}")))
    };
    Ok(verdict(held))
}

/// host_lost: a fleet worker that has not answered for DISPATCH_HOST_DEAD, a peer confirming
/// (hostlive.rs host_lost), asked once a reap (REAP_HOST). This machine is no worker to lose.
fn host_lost(pass: &mut Pass, host: &str) -> bool {
    if host == pass.fleet_host {
        return false;
    }
    pass.reap_host
        .entry(host.to_string())
        .or_insert_with(|| hostlive::host_lost(host))
        == "1"
}

/// The host_lost answer a reap holds for the worker, empty for none asked.
fn answer<'a>(pass: &'a Pass, host: &str) -> &'a str {
    pass.reap_host.get(host).map_or("", String::as_str)
}

/// lib/settle.sh `host_item_gone`; called by P231 (reap_once). Exit 0 when reap settles an item that
/// runs on a fleet worker: the worker itself is lost (host_lost), or only its Claude is gone. A worker
/// that answers keeps a tmux item (its tmux session is the witness, read before this), but a Claude
/// item that records session ids and no tmux session (a hand session in a hub window or a main
/// checkout) is judged by the worker's own Claude processes, two misses in a row (reap_confirm; a read
/// that cannot tell clears the first). This machine's agent-panel and processes cannot see it: read
/// there, razer-laptop holding the lease settled four live workstation sessions and started a second
/// session on one (2026-12-07, ar-4935 P3).
pub fn host_item_gone(
    pass: &mut Pass,
    slug: &str,
    host: &str,
    sess: &str,
    sids: &str,
    started: &str,
    agent: &str,
) -> Result<i32, String> {
    if host_lost(pass, host) {
        return Ok(0);
    }
    if !sess.is_empty() || sids.trim().is_empty() || !panel_lists(pass, agent) {
        return Ok(1);
    }
    let ids: Vec<&str> = sids.split_whitespace().collect();
    match hostlive::host_claude_live(host, &ids, &pass.panel_secs) {
        0 => {
            hostlive::live_mark(slug, answer(pass, host), None);
            reap_seen(pass, slug)?;
            Ok(1)
        }
        1 if past_reap_grace(pass, started) => {
            reap_confirm(pass, slug, &format!("Claude is not running on {host}"))
        }
        1 => Ok(1),
        _ => {
            reap_seen(pass, slug)?;
            Ok(1)
        }
    }
}

/// lib/settle.sh `host_session_live`; called by P231 (reap_once). Exit 1 only on evidence the tmux
/// session is gone (core.sh session_live), and a live read on a worker marks the run (host_live_mark).
/// The worker is asked first (host_lost): session_live reads one that does not answer as live, and a
/// mark stamped as a rebooted worker comes up would postdate the boot and hide it. A worker session the
/// pass asked already is answered from its SESSION_SNAP.
pub fn host_session_live(
    pass: &mut Pass,
    slug: &str,
    sess: &str,
    server: &str,
    host: &str,
) -> Result<i32, String> {
    if host.is_empty() {
        return Ok(verdict(hostlive::session_live(server, sess, "")));
    }
    host_lost(pass, host);
    let asked = (host != pass.fleet_host)
        .then(|| pass.session_snap.get(&format!("{host}|{server}|{sess}")))
        .flatten();
    let live = match asked {
        Some(rc) => *rc != 1,
        None => hostlive::session_live(server, sess, host),
    };
    if live {
        hostlive::live_mark(slug, answer(pass, host), None);
    }
    Ok(verdict(live))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    const RT: &str = r#"{"run_types":{
      "claude":{"kind":"harness","default":true,"harnesses":["claude","lazer"],"end_classifier":"claude","liveness":"panel","process_match":""},
      "codex":{"kind":"harness","default":false,"harnesses":["codex"],"end_classifier":"codex","liveness":"process","process_match":"agent-codex (run|resume)"}}}"#;

    fn pass_with(dir: &std::path::Path) -> Pass {
        Pass {
            dir: dir.to_path_buf(),
            profiles: RunTypes::parse("rt", RT),
            ..Pass::default()
        }
    }

    #[test]
    fn the_panel_keeps_claude_rows_and_old_rows_with_no_harness() {
        let rows = claude_rows(
            r#"{"session_id":"a","harness":"claude"}
{"session_id":"b","harness":"codex"}
{"session_id":"c"}"#,
        );
        let ids: Vec<_> = rows
            .iter()
            .map(|r| r.at("session_id").as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["a", "c"]);
    }

    #[test]
    fn a_row_is_the_items_by_its_session_id_else_by_its_tmux_target() {
        let rows = claude_rows(r#"{"session_id":"s1","target":"agents/lane-3:1.0"}"#);
        assert!(on_panel(&rows, "x", "y", "s0 s1"));
        assert!(on_panel(&rows, "agents", "lane-3", ""));
        // NEGATIVE CONTROL: recorded ids that are not on the panel, whatever the target says, and another session
        assert!(!on_panel(&rows, "agents", "lane-3", "s9"));
        assert!(!on_panel(&rows, "agents", "lane-4", ""));
        assert!(!on_panel(&claude_rows(r#"{"target":"/"}"#), "", "", ""));
    }

    #[test]
    fn only_an_old_budget_park_lapses() {
        let now = 1_000_000;
        let old = now - DISPATCH_ORPHAN_HOURS * 3600;
        assert!(park_lapsed(&format!("why=budget\nparked={old}\n"), now));
        // NEGATIVE CONTROL: a young budget park, a pr park, and a park with no time
        assert!(!park_lapsed(
            &format!("why=budget\nparked={}\n", old + 1),
            now
        ));
        assert!(!park_lapsed(&format!("why=pr\nparked={old}\n"), now));
        assert!(!park_lapsed("why=budget\n", now));
    }

    #[test]
    fn the_session_snapshot_reads_each_line_and_skips_a_bad_one() {
        let s = snap("razer|agents|lane-3 1\nasus|agents|lane-4 0\nno-rc\n");
        assert_eq!(s.get("razer|agents|lane-3"), Some(&1));
        assert_eq!(s.get("asus|agents|lane-4"), Some(&0));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn a_reap_settles_only_on_a_second_miss_past_the_confirm() {
        let tmp = Scratch::new("settle-confirm");
        let mut pass = pass_with(&tmp.0);
        pass.reap_confirm = Some(60);
        write(
            &miss_file(&pass, "old"),
            &format!("{}\n", clock::now() - 61),
        );
        write(&miss_file(&pass, "new"), &format!("{}\n", clock::now()));
        assert_eq!(reap_confirm(&mut pass, "old", "").unwrap(), 0);
        // NEGATIVE CONTROL: a miss inside the confirm window, and one a live read cleared
        assert_eq!(reap_confirm(&mut pass, "new", "").unwrap(), 1);
        reap_seen(&mut pass, "new").unwrap();
        assert!(!miss_file(&pass, "new").exists());
    }

    #[test]
    fn a_lost_record_holds_the_items_claude_or_its_session() {
        let tmp = Scratch::new("settle-restoring");
        let mut pass = pass_with(&tmp.0);
        pass.reap_lost = Some(vec![
            "sid:s1".into(),
            "agents/lane-3".into(),
            "hub/*".into(),
        ]);
        assert_eq!(
            restoring(&mut pass, "agents", "lane-9", "s0 s1").unwrap(),
            0
        );
        assert_eq!(restoring(&mut pass, "agents", "lane-3", "").unwrap(), 0);
        assert_eq!(restoring(&mut pass, "hub", "w", "s7").unwrap(), 0);
        // NEGATIVE CONTROL: an item whose Claude is not on a record holds no session by its lane name
        assert_eq!(restoring(&mut pass, "agents", "lane-3", "s2").unwrap(), 1);
        assert_eq!(restoring(&mut pass, "agents", "", "").unwrap(), 1);
    }

    #[test]
    fn a_run_label_is_its_run_type_capitalised() {
        let tmp = Scratch::new("settle-label");
        let mut pass = pass_with(&tmp.0);
        assert_eq!(run_label(&mut pass, "codex").unwrap(), "Codex");
        assert_eq!(run_label(&mut pass, "lazer").unwrap(), "Claude");
        // NEGATIVE CONTROL: no profile takes it, or the profile file failed its check
        assert_eq!(run_label(&mut pass, "ocfree").unwrap(), "");
        pass.profiles = None;
        assert_eq!(run_label(&mut pass, "codex").unwrap(), "");
    }

    #[test]
    fn a_process_witness_reads_only_a_process_run_type_past_its_grace() {
        let tmp = Scratch::new("settle-process");
        let mut pass = pass_with(&tmp.0);
        pass.proc_dir = tmp.0.join("proc");
        std::fs::create_dir_all(&pass.proc_dir).unwrap();
        pass.reap_grace = Some(600);
        assert_eq!(
            process_gone(&mut pass, "w1", "codex", "2020-01-01T00:00:00Z").unwrap(),
            0
        );
        // NEGATIVE CONTROL: a panel run type, a run inside its grace, and a profile file that failed its check
        assert_eq!(
            process_gone(&mut pass, "w1", "claude", "2020-01-01T00:00:00Z").unwrap(),
            1
        );
        let now = clock::utc_z(clock::now());
        assert_eq!(process_gone(&mut pass, "w1", "codex", &now).unwrap(), 1);
        pass.profiles = None;
        assert_eq!(
            process_gone(&mut pass, "w1", "codex", "2020-01-01T00:00:00Z").unwrap(),
            1
        );
    }
}
