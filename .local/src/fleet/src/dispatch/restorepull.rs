//! The P235 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/restore.sh and lib/fill.sh,
//! native. The restore walk (`cmd_restore` and its helpers) and the pull-after verbs run here in process; the fill
//! and promote ops keep their store ops (`fill.rs`, `promote.rs`, `approved.rs`), which this part drives with the
//! frame the bash built (the pass's gates, the idle pools) and reads back from their state file.
//!
//! Each `pub fn` is the bash function of the same name, its arguments the bash's positional ones, its answer the
//! bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`). A caller on the branch calls this, never
//! the bash. Two seams wait on other parts: `load_gates` (P231) fills `Pass::gates_out` and `gate_st`, and the machine
//! table a start places on (`place_frame`, P237's host maps) is empty here, so a resume starts on this machine.

use super::pace::has_tag;
use super::restore::{newest_owner, panes_dir, restore_defer_op, restore_page_op};
use super::switch::{load_gates, Pass};
use super::sys::{last_line, logline, own_tool, queue_read, show, TOOL};
use super::{claude_start::resume_mode, record, verbs};
use crate::ask::sys::{run, Opt};
use fleet_base::call::{emit, say, Call};
use fleet_base::json::{self, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

const US: char = '\x1f'; // ROW_US: the field separator of the store ops' state files and row lines
const GS: char = '\x1d'; // the frame separator of a walk's or a fill's stdin
const RESTORE_BY: &str = "fleet-dispatch restore";
/// RESTORE_PROMPT's default, `%s` the queue item: the first message of a reopened conversation whose item is running.
const RESTORE_PROMPT: &str = "fleet-dispatch restore reopened this session after its tmux server was lost (a crash or reboot). Carry on with queue item %s from where you stopped; first check what changed while you were down (git status, your PR, agent-queue show %s).";
/// A bound on rounds for board saves systemd merged, as KICK_ROUNDS (DISPATCH_PROMOTE_ROUNDS).
const PROMOTE_ROUNDS: &str = "3"; // mechanism: the 15-minute pass reads a save past it

/// A child read only by its exit: stdout dropped, stderr shown.
const MUTE: Opt = Opt {
    stdin: None,
    quiet: false,
    mute: true,
    err_out: false,
    capture_err: false,
    cwd: None,
    env: &[],
};

// --- the store ops the fill and the promote run, over the frame the bash built -------------------------------------

/// One `fleet-dispatch store <op>` over `stdin`: its answer, its status and, on a refusal, the last line it said.
pub(super) fn store(args: &[&str], stdin: &str, env: &[(&str, &str)]) -> crate::ask::sys::Ran {
    let me = own_tool();
    let mut words = vec![me.as_str(), "store"];
    words.extend(args);
    run(
        &words,
        &Opt {
            stdin: Some(stdin),
            env,
            ..Opt::default()
        },
    )
}

/// lib/row-facts.sh:47 `walk_env`: the day a walk and judged_keys read, `DISPATCH_TODAY`, for a child's env. The rest
/// of what the bash exported the entry's head sets in this process (entry.rs head), so a child inherits it.
pub fn walk_env(_pass: &mut Pass) -> Result<String, String> {
    Ok(fleet_base::env_set("DISPATCH_TODAY").unwrap_or_else(fleet_base::clock::today))
}

/// POOL_IDLE: `repo TAB pool` per repo whose CI runs on an idle pool (`store idle-repos`), once a pass.
fn pool_idle(pass: &mut Pass) -> String {
    pass.pool_idle
        .get_or_insert_with(|| {
            let classes =
                super::sys::or_home("DISPATCH_CLASSES", ".config/fleet-dispatch/classes.json");
            let r = store(&["idle-repos", &classes], "", &[("PROM_TIMEOUT", "5")]);
            if r.ok() {
                r.out
            } else {
                String::new()
            }
        })
        .clone()
}

/// The frame a fill or a walk reads on stdin: the pass's gates, a judged part, the idle pools, `\x1d` between.
pub(super) fn frame(pass: &mut Pass, judged: &str, with_pools: bool) -> String {
    let pools = if with_pools {
        pool_idle(pass)
    } else {
        String::new()
    };
    format!("{}{GS}{judged}{GS}{pools}", pass.gates_out)
}

/// lib/fill.sh:6 `picks_store`: one op of approved.rs over the pass's gates and idle pools; rc 1 when a read failed.
fn picks_store(pass: &mut Pass, op: &str) -> Result<i32, String> {
    load_gates(pass)?;
    let today = walk_env(pass)?;
    let routes = fleet_base::env_set("TRIAGE_ROUTES").unwrap_or_default();
    let input = frame(pass, "", true);
    let r = store(
        &[op],
        &input,
        &[("DISPATCH_TODAY", &today), ("TRIAGE_ROUTES", &routes)],
    );
    fleet_base::call::put(&r.out);
    Ok(r.code)
}

/// lib/fill.sh:16 `promote`: one row of a walk or a board read into the queue (`store promote-row`). On success
/// `pass.promoted` is the item it queued and `pass.epic_took` what an epic row took, both empty with none, and the
/// op's lines after the first (`queued <project>: <id>`) are printed. A refusal is the Err, its why also said on stderr.
pub fn promote(
    pass: &mut Pass,
    row: &str,
    tags: &str,
    task: &str,
    repeat: &str,
    mode: &str,
) -> Result<(), String> {
    let today = walk_env(pass)?;
    let routes = fleet_base::env_set("TRIAGE_ROUTES").unwrap_or_default();
    let args = promote_flags(pass, tags, task, repeat, mode);
    let gates = if pass.gates_out.is_empty() {
        String::new()
    } else {
        format!("{}{GS}", pass.gates_out)
    };
    let input = format!("{gates}{row}");
    let me = own_tool();
    let mut words = vec![me.as_str(), "store"];
    words.extend(args.iter().map(String::as_str));
    let r = run(
        &words,
        &Opt {
            stdin: Some(&input),
            capture_err: true,
            env: &[("DISPATCH_TODAY", &today), ("TRIAGE_ROUTES", &routes)],
            ..Opt::default()
        },
    );
    if !r.err.is_empty() {
        eprint!("{}", r.err);
    }
    if r.code != 0 {
        return Err(last_line(&r));
    }
    let (first, rest) = r.out.split_once('\n').unwrap_or((&r.out, ""));
    let (item, took) = first.split_once(US).unwrap_or((first, ""));
    pass.promoted = item.to_string();
    pass.epic_took = took.to_string();
    print!("{rest}");
    Ok(())
}

/// The `store promote-row` words of one promote: the call's own, then the pass's.
fn promote_flags(pass: &Pass, tags: &str, task: &str, repeat: &str, mode: &str) -> Vec<String> {
    let mut a: Vec<String> = ["promote-row", "--tags", tags].map(String::from).to_vec();
    let mut add = |on: bool, k: &str, v: &str| {
        if on {
            a.extend([k.to_string(), v.to_string()]);
        }
    };
    add(!task.is_empty(), "--task", task);
    add(!repeat.is_empty(), "--repeat", "1");
    add(!mode.is_empty(), "--mode", mode);
    add(pass.start_now, "--now", "1");
    add(pass.promote_restart, "--restart", "1");
    add(pass.promote_hand, "--hand", "1");
    add(!pass.promote_type.is_empty(), "--type", &pass.promote_type);
    add(!pass.gate_clear.is_empty(), "--clear", &pass.gate_clear);
    a
}

/// lib/fill.sh:30 `fill_op`: one fill.rs op over the pass's gates and idle pools. The op leaves what the pass reads in a
/// state file, which lands in the pass's fields. Its status is the fill's.
fn fill_op(
    pass: &mut Pass,
    op: &str,
    flags: &[(&str, String)],
    words: &[&str],
) -> Result<i32, String> {
    load_gates(pass)?;
    let today = walk_env(pass)?;
    let routes = fleet_base::env_set("TRIAGE_ROUTES").unwrap_or_default();
    let state = std::env::temp_dir().join(format!("fleet-fill-{}-{op}", std::process::id()));
    let pools = pool_idle(pass);
    let input = format!("{}{GS}{GS}{pools}{GS}", pass.gates_out);
    let args = fill_args(pass, op, &state.to_string_lossy(), flags, words);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = store(
        &refs,
        &input,
        &[("DISPATCH_TODAY", &today), ("TRIAGE_ROUTES", &routes)],
    );
    fleet_base::call::put(&r.out);
    let text = fs::read_to_string(&state).unwrap_or_default();
    let _ = fs::remove_file(&state);
    fill_land(pass, &text);
    Ok(r.code)
}

/// The `store <op>` words of one fill op: its state file, the pass's dry run and judge, then the caller's flags.
fn fill_args(
    pass: &Pass,
    op: &str,
    state: &str,
    flags: &[(&str, String)],
    words: &[&str],
) -> Vec<String> {
    let env = |k: &str| fleet_base::env_set(k).unwrap_or_default();
    let judge_rc = pass.run.judge_rc.map(|r| r.to_string()).unwrap_or_default();
    let pull = fleet_base::env_set("WORKER_PULL_SECS")
        .unwrap_or_else(|| crate::dispatch_constants::WORKER_PULL_SECS.to_string());
    let wake = fleet_base::env_set("DISPATCH_PROMOTE_WAKE").unwrap_or_else(|| {
        let base = fleet_base::env_set("XDG_STATE_HOME")
            .unwrap_or_else(|| format!("{}/.local/state", agent_core::session::home().display()));
        format!("{base}/notes/board.changed")
    });
    let rounds =
        fleet_base::env_set("DISPATCH_PROMOTE_ROUNDS").unwrap_or_else(|| PROMOTE_ROUNDS.into());
    let mut a: Vec<String> = [
        op,
        "--state",
        state,
        "--dry",
        if pass.dry { "1" } else { "0" },
        "--fresh",
        &pass.fresh_board,
        "--judge-rc",
        &judge_rc,
        "--pull-secs",
        &pull,
        "--wake-file",
        &wake,
        "--rounds",
        &rounds,
        "--scratch",
        &env("SCRATCH"),
    ]
    .map(String::from)
    .to_vec();
    if fleet_base::env_set("JUDGE_NOWAIT").is_some() {
        a.extend(["--nowait".to_string(), "1".to_string()]);
    }
    for (k, v) in flags {
        a.extend([k.to_string(), v.clone()]);
    }
    if !words.is_empty() {
        a.push("--".to_string());
        a.extend(words.iter().map(|w| w.to_string()));
    }
    a
}

/// What a fill op left in its state file lands in the pass's fields; its judge's exit and reason land in the
/// pass's run, the one home settle reads them from (lib/pass.sh had one JUDGE_RC and JUDGE_WHY).
fn fill_land(pass: &mut Pass, text: &str) {
    let f: Vec<&str> = text.trim_end_matches('\n').split(US).collect();
    let at = |i: usize| f.get(i).copied().unwrap_or("");
    if at(0) == "1" {
        pass.filled = at(1).into();
        pass.fill_held = at(2).into();
        pass.floor_short = at(3).into();
        pass.fill_drained = at(4).into();
    }
    if !at(7).is_empty() {
        pass.fresh_board = at(7).into();
    }
    if !at(5).is_empty() {
        pass.run.judge_rc = at(5).parse().ok();
    }
    if !at(6).is_empty() {
        pass.run.judge_why = at(6).into();
    }
    if !at(8).is_empty() {
        pass.queue_moved = true;
    }
}

/// lib/fill.sh:51 `fill_day`: promote every row the day picks offer into the queue; the pass calls it once, early.
pub fn fill_day(pass: &mut Pass) -> Result<i32, String> {
    fill_op(pass, "fill-day", &[], &[])
}

/// lib/fill.sh:52 `promote_ready`.
pub fn promote_ready(pass: &mut Pass) -> Result<i32, String> {
    let flags = [
        ("--drained", pass.fill_drained.clone()),
        ("--started", pass.run.started.to_string()),
    ];
    fill_op(pass, "promote-ready", &flags, &[])
}

/// lib/fill.sh:53 `judge_once`.
pub fn judge_once(pass: &mut Pass) -> Result<i32, String> {
    fill_op(pass, "judge-once", &[], &[])
}

/// lib/fill.sh:55 `cmd_fill`: `fleet-dispatch fill` by hand.
pub fn cmd_fill(pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    fill_op(pass, "fill", &[], rest)
}

/// lib/fill.sh:128 `take_approved_rows`: the human's rows whose #ask/<id>/<option> gate cleared become the agent's.
pub fn take_approved_rows(pass: &mut Pass) -> Result<i32, String> {
    picks_store(pass, "take-approved")
}

// --- pull-after ------------------------------------------------------------------------------------------------

/// lib/core.sh:203 `start_session`: THE way an agent starts a session (`store start`, startrun.rs), its stdout dropped.
/// The machine table a start places on is P237's `place_frame`; empty here.
pub fn start_session(pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    start_with(pass, rest, &[], false)
}

/// The `store start` words: `--dry` is one of the start's own arguments, so it comes after the `--`.
pub(super) fn start_words<'a>(dry: bool, rest: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["start", "--"];
    if dry {
        args.push("--dry");
    }
    args.extend(rest);
    args
}

/// `start_session`, its stdout dropped when `mute` (restore's `>/dev/null`), `env` added to the start's.
fn start_with(
    pass: &mut Pass,
    rest: &[&str],
    env: &[(&str, &str)],
    mute: bool,
) -> Result<i32, String> {
    let args = start_words(pass.dry, rest);
    let mut all: Vec<(&str, &str)> = vec![("START_PULL", "")];
    all.extend(env);
    let r = store(&args, "", &all);
    if !mute {
        fleet_base::call::put(&r.out);
    }
    Ok(r.code)
}

/// The open board rows gated `#after/<id>`, on Tasks or in `## Waiting`, agent rows and epics only, as
/// {profile, project, owner, key, raw} (the rows a waiting release holds back stay there).
fn after_rows(board: &Value, id: &str) -> Vec<Value> {
    let gate = format!("after/{id}");
    let version = |project: &str| {
        board
            .at("projects")
            .items()
            .iter()
            .find(|p| p.str_at("project") == project)
            .map(|p| p.at("version"))
    };
    let tasks = board.at("rows").items().iter();
    let waiting =
        board
            .at("waiting")
            .items()
            .iter()
            .filter(|r| match version(r.str_at("project")) {
                None | Some(Value::Null) => true,
                Some(v) => v == r.at("version"),
            });
    tasks
        .chain(waiting)
        .filter(|r| {
            r.str_at("state") == "open"
                && r.get("id").is_some_and(|i| !i.is_null())
                && (r.str_at("owner") == "agent" || r.str_at("type") == "epic")
                && r.at("tags")
                    .items()
                    .iter()
                    .any(|t| t.as_str() == Some(&gate))
        })
        .map(|r| {
            let raw = ["raw", "text"]
                .iter()
                .map(|k| r.str_at(k))
                .find(|s| !s.is_empty())
                .unwrap_or("");
            Value::obj(vec![
                ("profile", Value::Str(r.str_at("profile").into())),
                ("project", r.at("project").clone()),
                ("owner", r.at("owner").clone()),
                ("key", r.at("id").clone()),
                ("raw", Value::Str(raw.into())),
            ])
        })
        .collect()
}

/// `^- \[.\] ` off a board row's words.
fn row_task(raw: &str) -> &str {
    let b = raw.as_bytes();
    if b.len() >= 6
        && raw.starts_with("- [")
        && b[4] == b']'
        && b[5] == b' '
        && raw.is_char_boundary(4)
    {
        &raw[6..]
    } else {
        raw
    }
}

/// lib/fill.sh:66 `cmd_pull_after [--queue-only] <row id>`: the open board rows gated #after/<row id>, pulled the moment
/// that row's item closed ok, so a plan's next phase waits for no pass. Each is promoted as a pass would (its other gates
/// still hold it); a row it could not queue gets a log line. An urgent or high one is started at once, a low one waits
/// its turn. The ok close is the proof, so the row's after/ counts clear here (`gate_clear`). Under the promote hold
/// nothing is pulled; --queue-only queues the rows and starts none, and the dispatch hold lets only a review start.
pub fn cmd_pull_after(pass: &mut Pass, rest: &[&str]) -> Result<i32, String> {
    let (id, queue_only) = match pull_words(rest) {
        Ok(w) => w,
        Err(rc) => return Ok(rc),
    };
    if let Some(held) = verbs::held_line("promote") {
        let why = held.strip_prefix("held: ").unwrap_or(&held);
        say(
            TOOL,
            &format!(
                "pull-after {id}: promote is held, so the rows after it stay on the board ({why})"
            ),
        );
        return Ok(0);
    }
    let starts = if queue_only {
        Starts::None
    } else if !verbs::held("dispatch") {
        Starts::All
    } else if super::gate::hold_why(true).is_empty() {
        Starts::Reviews
    } else {
        Starts::None
    };
    let listed = run(&["notes", "board", "--json", "--waiting"], &Opt::quiet());
    let Some(board) = Some(listed)
        .filter(|r| r.ok())
        .and_then(|r| json::parse(&r.out))
    else {
        say(
            TOOL,
            &format!(
                "pull-after {id}: notes board --json failed, so a pass promotes the rows after it"
            ),
        );
        return Ok(1);
    };
    let saved = std::mem::replace(&mut pass.gate_clear, format!("after/{id}"));
    let done = after_rows(&board, id)
        .iter()
        .try_for_each(|c| pull_row(pass, id, c, starts));
    pass.gate_clear = saved;
    done.map(|()| 0)
}

/// Which of the pulled rows' items pull-after starts itself.
#[derive(Clone, Copy, PartialEq)]
enum Starts {
    All,
    Reviews,
    None,
}

/// The row id and --queue-only of a pull-after call; Err is the exit of a call that said what was wrong.
fn pull_words<'a>(rest: &[&'a str]) -> Result<(&'a str, bool), i32> {
    let (mut id, mut queue_only) = ("", false);
    for a in rest {
        match *a {
            "--queue-only" => queue_only = true,
            a if a.starts_with('-') => {
                say(TOOL, &format!("pull-after: unknown argument: {a}"));
                return Err(2);
            }
            a => id = a,
        }
    }
    if id.is_empty() {
        say(
            TOOL,
            "usage: fleet-dispatch pull-after [--queue-only] <row id>",
        );
        return Err(2);
    }
    Ok((id, queue_only))
}

/// One row after `id`: promoted as a pass would, then started at once when urgent or high.
fn pull_row(pass: &mut Pass, id: &str, c: &Value, starts: Starts) -> Result<(), String> {
    pass.promoted.clear();
    let key = c.str_at("key").to_string();
    let task = row_task(c.str_at("raw")).to_string();
    if let Err(why) = promote(pass, &c.to_json(), "", &task, "", "") {
        let why = why.strip_prefix("fleet-dispatch: ").unwrap_or(&why);
        logline(&format!("pull-after {id}: row {key} was not queued: {why}"));
        return Ok(());
    }
    // A plan row whose chain filed every phase on its own row queued nothing to start.
    if pass.promoted.is_empty() || starts == Starts::None {
        return Ok(());
    }
    let item = pass.promoted.clone();
    let it = show(&item).unwrap_or_default();
    if starts == Starts::Reviews && !has_tag(&it, "validate") {
        return Ok(());
    }
    let pri = it.str_at("priority").to_string();
    // Normal and low wait for a pass, as at agent-queue add (waits_turn): only urgent and high jump.
    if pri == "normal" || pri == "low" {
        say(
            TOOL,
            &format!("pull-after {id}: {item} is {pri} priority, so a pass starts it in its turn"),
        );
        return Ok(());
    }
    if start_session(pass, &["--item", &item])? != 0 {
        say(
            TOOL,
            &format!("pull-after {id}: {item} could not start now, so it stays queued for a pass"),
        );
    }
    Ok(())
}

/// lib/fill.sh:112 `pull_closed_after`: pull-after --queue-only each row id an #after/ gate waited on at the last pass
/// that reads clear now. A row closed with no queue item runs no pull event, so its rows waited for a pass. Reads
/// `load_gates` (a gate keyed @<row> is a grant, not an order); a failed read leaves the file as it was.
pub fn pull_closed_after(pass: &mut Pass) -> Result<i32, String> {
    if !pass.gates_failed.is_empty() {
        return Ok(0);
    }
    let file = pass.dir.join("after-pending");
    let mut now: Vec<String> = pass
        .gate_st
        .iter()
        .filter(|(g, s)| {
            g.starts_with("after/") && g.len() > 6 && !g.contains('@') && s.as_str() == "pending"
        })
        .map(|(g, _)| g["after/".len()..].to_string())
        .collect();
    now.sort_unstable();
    let pending = fs::read_to_string(&file).ok();
    for id in pending
        .iter()
        .flat_map(|t| t.lines())
        .filter(|l| !l.is_empty())
    {
        if pass.gate_st.get(&format!("after/{id}")).map(String::as_str) != Some("clear") {
            continue;
        }
        if cmd_pull_after(pass, &["--queue-only", id]).unwrap_or(1) != 0 {
            say(
                TOOL,
                &format!(
                    "pull_closed_after: pull-after {id} failed, so a pass ranks the rows after it"
                ),
            );
        }
    }
    let text: String = now.iter().map(|id| format!("{id}\n")).collect();
    agent_core::files::replace(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(0)
}

// --- restore ---------------------------------------------------------------------------------------------------

/// The spin-down store, where a window asked to close leaves its marker; None when it does not resolve.
fn spin_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(root) = fleet_base::test_util::calls::var("AGENT_STORE_DIR") {
        return Some(Path::new(&root).join("spin-down"));
    }
    agent_core::store::dir("spin-down").ok()
}

/// lib/restore.sh:19 `wound_down`: it asked to close: armed, or fired since its window last showed in a record.
/// wind-down disarm clears both on the next prompt, so a conversation taken up again is reopened.
fn wound_down(id: &str, spin: &Path) -> bool {
    let Ok(rd) = fs::read_dir(spin) else {
        return false;
    };
    let armed = |rest: &str| rest.starts_with(['r', 'f']);
    let infix = format!("__{id}.");
    rd.filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .any(|n| {
            n.strip_prefix(&format!("{id}.")).is_some_and(armed)
                || n.match_indices(&infix)
                    .any(|(i, m)| armed(&n[i + m.len()..]))
        })
}

fn is_gone(cwd: &str) -> bool {
    !Path::new(cwd).is_dir()
}

/// lib/restore.sh:43 `tree_note`: what a dry run says restore_tree would do first.
fn tree_note(cwd: &str, gone: bool) -> &'static str {
    if gone {
        " (gone: wt revive is tried first)"
    } else if agent_core::forge::remote::is_linked_checkout(cwd) {
        " (a linked worktree: wt revive checks its branch first)"
    } else {
        ""
    }
}

/// lib/restore.sh:27 `restore_tree`: put back the tree a conversation resumes in, or say why it is skipped (false).
/// A reaped worktree is revived (wt revive, as agent-ask reopen does): claude --resume finds the conversation by the
/// directory it ran in. A linked worktree still there goes through wt revive too, which refuses one wt new re-cut for
/// another branch, so the conversation is not resumed in another session's tree (ar-7353). A folder wt cannot put back
/// (or one it puts back without this subdirectory) is listed, not reopened.
fn restore_tree(pane: &str, cwd: &str, id: &str, gone: bool) -> bool {
    if !gone && !agent_core::forge::remote::is_linked_checkout(cwd) {
        return true;
    }
    let branch = crate::session_registry::conversation_branch(id).unwrap_or_default();
    let r = run(
        &["wt", "revive", cwd, "--branch", &branch],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    let said = if r.ok() {
        r.out
            .trim_end_matches('\n')
            .rsplit('\n')
            .next()
            .filter(|l| !l.is_empty())
            .map_or_else(|| last_line(&r), str::to_string)
    } else {
        last_line(&r)
    };
    if !r.ok() {
        if gone {
            emit(format!(
                "{pane}: {cwd} is gone and wt could not put it back ({said}), skipped (claude --resume {id})"
            ));
        } else {
            emit(format!(
                "{pane}: {cwd} is on another branch than its conversation now ({said}), skipped (claude --resume {id})"
            ));
        }
        return false;
    }
    emit(format!("{pane}: {said}"));
    if !Path::new(cwd).is_dir() {
        emit(format!(
            "{pane}: wt put the tree back but {cwd} is not in it, skipped (claude --resume {id})"
        ));
        return false;
    }
    true
}

/// agent-core wake take: true when one wake is taken from the shared budget, else false with `pass.wake_refused`
/// set to its words; one refusal refuses every take after it in this process (lib/core.sh wake_take).
pub(super) fn wake_take(pass: &mut Pass, who: &str, what: &str) -> bool {
    if !pass.wake_refused.is_empty() {
        return false;
    }
    let r = run(&["agent-core", "wake", "take", who, what], &Opt::default());
    if r.ok() {
        return true;
    }
    let said = r.out.trim_end_matches('\n');
    pass.wake_refused = if said.is_empty() {
        format!("waits: agent-core wake take exit {}", r.code)
    } else {
        said.to_string()
    };
    false
}

/// The record's `at` as epoch seconds, when its server was last seen alive; None when it does not read.
fn alive_at(at: &str) -> Option<String> {
    fleet_base::clock::epoch_of(at).map(|t| t.to_string())
}

/// lib/restore.sh:61 `restore_world`: reopen each conversation of one lost record as a window of the session it was in,
/// through start, with the running queue item that lists its Claude session (`agent-queue mine --sid --newest`: when
/// several do, a running one, then the one updated last), so the item records where it runs again. A claude
/// conversation whose item is running gets RESTORE_PROMPT as its first message and carries on; any other comes back
/// at an empty prompt. A prompted reopen is a wake (it reruns the session's gate, suite or Unity run) and is paced
/// (agent-core wake take): one past the batch is left for a later pass, listed in `pass.restore_owed`. Consumed only
/// when every reopen worked and none is owed, and only as read at the start, under record's lock. Each reopened pane
/// is tagged @fleet_restored with the record's time, so fleet-sessions runs its close timer on from the quiet it had
/// then. rc 1 when a reopen failed, 2 when the walk could not be finished because the running sessions or the
/// spin-down store do not read: that record is not in `restore_walked`, so it stays owed and the minute record walks
/// it again.
fn restore_world(pass: &mut Pass, f: &Path, dry: bool) -> i32 {
    let Some(spin) = spin_dir() else {
        return 2;
    };
    let Ok(walked) = fs::read(f) else {
        return 2;
    };
    let record = json::parse(&String::from_utf8_lossy(&walked)).unwrap_or(Value::Null);
    let srv = record.str_at("server").to_string();
    if !dry && !run(&["tmx", "ensure", &srv], &MUTE).ok() {
        say(TOOL, &format!("restore: tmx ensure {srv} failed"));
    }
    let mut walk = Walk {
        srv,
        alive: alive_at(record.str_at("at")),
        pane_file: f.with_file_name(format!(".restore-pane-{}", std::process::id())),
        dry,
        failed: 0,
        opened: 0,
        owed: 0,
    };
    let mut unread = false;
    for p in record.at("panes").items() {
        let at = format!(
            "{}:{}:{}",
            walk.srv,
            p.str_at("session"),
            p.str_at("window")
        );
        match pane_gate(f, &at, p, &spin) {
            Gate::Skip => {}
            Gate::Unread => {
                unread = true;
                break;
            }
            Gate::Go => walk.reopen(pass, &at, p),
        }
    }
    let _ = fs::remove_file(&walk.pane_file);
    walk.finish(pass, f, &walked, unread)
}

/// One record's walk: the server, when it was last seen alive, and what the panes so far came to.
struct Walk {
    srv: String,
    alive: Option<String>,
    pane_file: PathBuf,
    dry: bool,
    failed: i32,
    opened: i32,
    owed: i32,
}

/// What the checks before a pane's reopen decided.
enum Gate {
    Skip,
    Unread,
    Go,
}

/// A pane with no conversation, one wound down on purpose or one already running is skipped; a running list that does
/// not read stops the walk. Not claude_pid_live, which reads a failed read as live: the pane would be skipped and the
/// record consumed.
fn pane_gate(f: &Path, at: &str, p: &Value, spin: &Path) -> Gate {
    let (cwd, id) = (p.str_at("cwd"), p.str_at("claude"));
    if id.is_empty() {
        emit(format!("{at}: no conversation, not reopened ({cwd})"));
        return Gate::Skip;
    }
    if wound_down(id, spin) {
        emit(format!("{at}: wound down on purpose, skipped"));
        return Gate::Skip;
    }
    match run(&["agent-core", "live", "alive", id], &Opt::default()).code {
        0 => {
            emit(format!("{at}: already running, skipped"));
            Gate::Skip
        }
        1 => Gate::Go,
        rc => {
            say(
                TOOL,
                &format!(
                    "restore: the running sessions cannot be read (agent-core live alive: rc {rc}), so {at} and the panes after it are not reopened and {} is kept",
                    f.display()
                ),
            );
            Gate::Unread
        }
    }
}

/// What a pane is reopened as: its queue item (when it is the newest owner of the conversation), the mode, and the
/// prompt a running claude item carries on with.
struct Plan {
    item: String,
    mode: String,
    prompt: String,
    said: &'static str,
}

impl Plan {
    fn of(id: &str) -> Plan {
        let queued = queue_read(&["mine", "--sid", id, "--newest"]);
        let item = if queued.ok() {
            queued.out.trim().to_string()
        } else {
            String::new()
        };
        let it = if item.is_empty() {
            Value::Null
        } else {
            show(&item).unwrap_or(Value::Null)
        };
        let mode = resume_mode(id, it.str_at("mode"));
        if !newest_owner(&it, id) {
            return Plan::bare(mode);
        }
        let agent = Some(it.str_at("agent"))
            .filter(|a| !a.is_empty())
            .unwrap_or("claude");
        if it.str_at("state") != "running" || agent != "claude" {
            return Plan {
                item,
                ..Plan::bare(mode)
            };
        }
        let template =
            fleet_base::env_set("RESTORE_PROMPT").unwrap_or_else(|| RESTORE_PROMPT.into());
        Plan {
            prompt: template.replace("%s", &item),
            said: ", prompted to carry on",
            item,
            mode,
        }
    }

    fn bare(mode: String) -> Plan {
        Plan {
            item: String::new(),
            mode,
            prompt: String::new(),
            said: "",
        }
    }

    fn for_item(&self) -> String {
        if self.item.is_empty() {
            String::new()
        } else {
            format!(" for queue item {}", self.item)
        }
    }
}

impl Walk {
    /// Reopen one pane: planned, paced when it is a wake, its tree restored, started, its quiet tagged.
    fn reopen(&mut self, pass: &mut Pass, at: &str, p: &Value) {
        let (cwd, id) = (p.str_at("cwd"), p.str_at("claude"));
        let gone = is_gone(cwd);
        let plan = Plan::of(id);
        let for_item = plan.for_item();
        if self.dry {
            let batch = if plan.prompt.is_empty() {
                ""
            } else {
                ", in a wake batch"
            };
            emit(format!(
                "{at}: would reopen {id} in {cwd}{} ({}){for_item}{}{batch}",
                tree_note(cwd, gone),
                plan.mode,
                plan.said
            ));
            return;
        }
        if !plan.prompt.is_empty() && !wake_take(pass, "restore", id) {
            let item_note = if plan.item.is_empty() {
                String::new()
            } else {
                format!(" (queue item {})", plan.item)
            };
            emit(format!("{at}: {}{item_note}", pass.wake_refused));
            pass.restore_owed.push(id.to_string());
            self.owed += 1;
            return;
        }
        // Its tree first, once its wake batch is due, so an owed pane's tree is not cut early.
        if !restore_tree(at, cwd, id, gone) {
            return;
        }
        self.launch(pass, at, p, &plan);
    }

    /// Start the pane's conversation again, then tag its quiet.
    fn launch(&mut self, pass: &mut Pass, at: &str, p: &Value, plan: &Plan) {
        let (sess, win, cwd, id) = (
            p.str_at("session"),
            p.str_at("window"),
            p.str_at("cwd"),
            p.str_at("claude"),
        );
        let project = project_map::project_for_path(cwd);
        let mut args = vec![
            "--project",
            &project,
            "--server",
            &self.srv,
            "--session",
            sess,
            "--window",
            win,
            "--cwd",
            cwd,
            "--resume",
            id,
        ];
        if !plan.item.is_empty() {
            args.extend(["--item", &plan.item]);
        }
        if !plan.prompt.is_empty() {
            args.extend(["--prompt", &plan.prompt]);
        }
        let pane_s = self.pane_file.to_string_lossy().into_owned();
        if start_with(pass, &args, &[("START_PANE_FILE", &pane_s)], true) != Ok(0) {
            self.failed += 1;
            return;
        }
        let pane = fs::read_to_string(&self.pane_file).unwrap_or_default();
        emit(format!(
            "{at}: reopened in {}{}{}",
            plan.mode,
            plan.for_item(),
            plan.said
        ));
        self.opened += 1;
        self.tag_quiet(at, pane.trim());
    }

    /// Its claude is new but its conversation is not: fleet-sessions adds the quiet it had when the server was last
    /// seen to its age, so a window closed-now before the reboot closes now again, not an hour after its reopen, and
    /// the outage itself is not quiet (ar-4141). The option dies with the pane.
    fn tag_quiet(&self, at: &str, pane: &str) {
        let Some(alive) = self.alive.as_deref().filter(|_| !pane.is_empty()) else {
            say(
                TOOL,
                &format!("restore: {at} has no pane or record time to tag @fleet_restored; it closes an hour after its reopen"),
            );
            return;
        };
        let tag = [
            "tmux",
            "-L",
            &self.srv,
            "set-option",
            "-pq",
            "-t",
            pane,
            "@fleet_restored",
            alive,
        ];
        if !run(&tag, &Opt::default()).ok() {
            say(
                TOOL,
                &format!("restore: could not tag {at} @fleet_restored; it closes an hour after its reopen"),
            );
        }
    }

    /// The walk's last words and its exit: 2 when it stopped early, 1 when a reopen failed or one is owed.
    fn finish(&self, pass: &mut Pass, f: &Path, walked: &[u8], unread: bool) -> i32 {
        let (srv, opened, failed, owed) = (&self.srv, self.opened, self.failed, self.owed);
        if unread {
            emit(format!(
                "{srv}: reopened {opened}, failed {failed}, stopped early"
            ));
            return 2;
        }
        pass.restore_walked.push(f.to_path_buf());
        if self.dry {
            return 0;
        }
        emit(format!("{srv}: reopened {opened}, failed {failed}"));
        if owed != 0 {
            emit(format!("{srv}: {owed} wait for a wake batch"));
            return i32::from(failed > 0);
        }
        if failed != 0 {
            return 1;
        }
        consume(f, walked, srv)
    }
}

/// The walk's last step: the record becomes `<server>.restored.json`, under record's lock, only if it did not grow.
fn consume(f: &Path, walked: &[u8], srv: &str) -> i32 {
    let lock = File::create(panes_dir().join(".lock")).and_then(|l| l.lock().map(|()| l));
    if lock.is_err() {
        return 1;
    }
    if fs::read(f).ok().as_deref() != Some(walked) {
        emit(format!(
            "{srv}: its record grew during the restore; rerun fleet-dispatch restore"
        ));
        return 1;
    }
    let done = f.with_file_name(format!("{}.restored.json", srv_name(f)));
    // A real move: the walked record becomes its .restored.json, so the next restore does not walk it again.
    #[allow(clippy::disallowed_methods)]
    let moved = fs::rename(f, done);
    i32::from(moved.is_err())
}

/// The server a `<server>.lost.json` record is of: the name before the suffix.
fn srv_name(f: &Path) -> String {
    let name = f
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(".lost.json").unwrap_or(&name).to_string()
}

/// lib/restore.sh:213 `unwalked_lost`: true when a lost record in `dir` (panes_dir) exists that this walk did not read.
fn unwalked_lost(dir: &Path, walked: &[PathBuf]) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.filter_map(Result::ok).any(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.ends_with(".lost.json") && !n.starts_with('.') && !walked.contains(&e.path())
    })
}

/// lib/restore.sh:186 `restore_pace`: after a walk: while a conversation waits for a wake batch, the load hold `restore`
/// stands, its roster the ones still waiting (re-set when that changes, a hold someone else set left alone), and the
/// owed marker tells the minute record to walk again (record.rs restore_tick). A load hold, as a fleet-pace `hold`
/// is: the machine reads HOLD until it is back under the low mark, so dispatch starts nothing new meanwhile and the
/// next batch wakes only on CLEAR. Once none waits, the hold is released (only the one restore set) and the marker
/// goes; a walk of one --server leaves both to a full walk.
fn restore_pace(pass: &Pass, server: &str) {
    let owed = pass.restore_owed.len();
    let shown = run(&["agent-hold", "show", "restore"], &Opt::quiet());
    let hold = if shown.ok() { shown.out } else { String::new() };
    let field = |k: &str| {
        hold.lines()
            .find_map(|l| l.strip_prefix(k))
            .unwrap_or("")
            .to_string()
    };
    let marker = super::restore::owed_file();
    if owed > 0 {
        let roster = pass.restore_owed.join(",");
        if hold.is_empty() || (field("by: ") == RESTORE_BY && field("roster: ") != roster) {
            let why = format!(
                "a restore wakes its reopened sessions within the wake budget, on CLEAR; {owed} wait for a batch"
            );
            let set = run(
                &[
                    "agent-hold",
                    "set",
                    "restore",
                    "--kind",
                    "load",
                    "--by",
                    RESTORE_BY,
                    "--roster",
                    &roster,
                    &why,
                ],
                &MUTE,
            );
            if !set.ok() {
                say(TOOL, "restore: could not set the restore hold");
            }
        }
        agent_core::files::report_write(&marker, fs::write(&marker, format!("{owed}\n")));
        emit(format!(
            "restore: {owed} wait for the wake budget; the minute record wakes the next on CLEAR"
        ));
    } else if server.is_empty() && unwalked_lost(&panes_dir(), &pass.restore_walked) {
        // A lost record this walk never read (restore --defer handed it over while the walk ran, or the running
        // sessions could not be read) is still owed.
        agent_core::files::report_write(&marker, fs::write(&marker, "0\n"));
    } else if server.is_empty() {
        let _ = fs::remove_file(&marker);
        if field("by: ") == RESTORE_BY && run(&["agent-hold", "release", "restore"], &MUTE).ok() {
            emit("restore: every conversation is awake; released the restore hold");
        }
    }
}

/// The server a lost record is of, `<server>.lost.json` in the panes directory; None for any other file.
fn lost_server(p: &Path) -> Option<&str> {
    let name = p.file_name()?.to_str()?;
    if name.starts_with('.') {
        return None;
    }
    name.strip_suffix(".lost.json")
}

/// This machine's lost records, that server's alone when one is named, in the order a shell glob lists them.
fn lost_records(server: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(panes_dir())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| lost_server(p).is_some_and(|s| server.is_empty() || s == server))
        .collect();
    found.sort();
    found
}

/// lib/restore.sh:160 `restore_here`: walk this machine's lost records (that server's alone when named), then pace what
/// they still owe. A walk in fleet-restore.service has nobody reading its output, so it pages (FLEET_RESTORE_PAGE); a
/// failed start is not retried each minute, a walk that could not be finished is. The caller holds the restore lock.
fn restore_here(pass: &mut Pass, dry: bool, server: &str) -> bool {
    pass.restore_owed.clear();
    pass.restore_walked.clear();
    let (mut failed, mut unread) = (false, false);
    let records = lost_records(server);
    if records.is_empty() {
        emit("restore: no lost server on record");
    }
    for f in records.iter().filter(|f| File::open(f).is_ok()) {
        match restore_world(pass, f, dry) {
            0 => {}
            2 => unread = true,
            _ => failed = true,
        }
    }
    if !dry {
        restore_pace(pass, server);
    }
    if !dry && fleet_base::env_set("FLEET_RESTORE_PAGE").is_some() && (failed || unread) {
        let kinds: Vec<&str> = [failed.then_some("failed"), unread.then_some("unread")]
            .into_iter()
            .flatten()
            .collect();
        let mut args = vec!["restore-page".to_string()];
        args.extend(kinds.iter().map(|k| k.to_string()));
        if let Ok(c) = Call::parse(&args, &[]) {
            let _ = restore_page_op(&c);
        }
    }
    !(failed || unread)
}

/// lib/restore.sh:126 `cmd_restore [--server S] [--dry-run] [--here] [--defer]`: the one verb after a lost server or a
/// reboot: this machine's lost servers, then, on the lease holder, each fleet worker's on that worker, unless --here. A
/// record first, so a death the minute timer has not seen yet counts, and a server already restarted by hand is not
/// missed. The wakes are paced (restore_pace): the rest wake from the minute record.
pub fn cmd_restore(pass: &mut Pass, words: &[&str]) -> Result<i32, String> {
    let w = match restore_words(words) {
        Ok(w) => w,
        Err(rc) => return Ok(rc),
    };
    pass.dry = pass.dry || w.dry;
    let mut rc = 0;
    record::record_here();
    if w.defer {
        let deferred =
            Call::parse(&["restore-defer".to_string()], &[]).and_then(|c| restore_defer_op(&c));
        if deferred != Ok(0) {
            rc = 1;
        }
    } else {
        // One walk at a time, so a hand restore and the minute's next batch never reopen one conversation twice.
        // The lock is a std File, close-on-exec, so nothing the walk starts holds it once the walk ends.
        let lock =
            File::create(panes_dir().join(".restore.lock")).and_then(|l| l.lock().map(|()| l));
        let Ok(_held) = lock else {
            return Ok(1);
        };
        if !restore_here(pass, w.dry, &w.server) {
            rc = 1;
        }
    }
    if !w.here
        && run(&["fleet-lease", "held"], &Opt::silent()).ok()
        && record::on_each_worker("restore", &w.worker_args()) != 0
    {
        rc = 1;
    }
    Ok(rc)
}

/// The words of `restore`: the server to walk, --dry-run, --here, --defer.
#[derive(Default)]
struct RestoreWords {
    server: String,
    dry: bool,
    here: bool,
    defer: bool,
}

impl RestoreWords {
    /// What a worker's own restore is asked: the walk's shape, never --here.
    fn worker_args(&self) -> Vec<String> {
        let mut a = Vec::new();
        if !self.server.is_empty() {
            a.extend(["--server".to_string(), self.server.clone()]);
        }
        for (on, flag) in [(self.dry, "--dry-run"), (self.defer, "--defer")] {
            if on {
                a.push(flag.to_string());
            }
        }
        a
    }
}

/// The words of a restore call; Err is the exit of a call that said what was wrong.
fn restore_words(words: &[&str]) -> Result<RestoreWords, i32> {
    let mut w = RestoreWords::default();
    let mut it = words.iter();
    while let Some(&a) = it.next() {
        match a {
            "--server" => match it.next() {
                Some(v) => w.server = (*v).to_string(),
                None => {
                    say(TOOL, "restore: --server needs a value");
                    return Err(2);
                }
            },
            "--dry-run" => w.dry = true,
            "--here" => w.here = true,
            "--defer" => w.defer = true,
            a => {
                say(TOOL, &format!("restore: unknown argument: {a}"));
                return Err(2);
            }
        }
    }
    if w.defer && (!w.server.is_empty() || w.dry) {
        say(
            TOOL,
            "restore: --defer hands over the walk of every lost server and walks nothing, so it takes no --server or --dry-run",
        );
        return Err(2);
    }
    Ok(w)
}

#[cfg(test)]
mod walk_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_dry_start_puts_dry_after_the_dashes() {
        assert_eq!(
            start_words(true, &["--item", "x"]),
            ["start", "--", "--dry", "--item", "x"]
        );
        assert_eq!(
            start_words(false, &["--item", "x"]),
            ["start", "--", "--item", "x"]
        );
    }

    #[test]
    fn a_window_asked_to_close_is_wound_down_by_either_name() {
        let d = Scratch::new("wound-down");
        for name in ["c1.r1", "box__c2.f9", "c3.x", ".c4.r1", "c5"] {
            fs::write(d.0.join(name), "").unwrap();
        }
        assert!(wound_down("c1", &d.0));
        assert!(wound_down("c2", &d.0));
        // NEGATIVE CONTROL: another suffix, a hidden file, a bare name and an id that is a prefix
        assert!(!wound_down("c3", &d.0));
        assert!(!wound_down("c4", &d.0));
        assert!(!wound_down("c5", &d.0));
        assert!(!wound_down("c", &d.0));
    }

    #[test]
    fn a_row_task_loses_its_checkbox_only() {
        assert_eq!(row_task("- [ ] fix it"), "fix it");
        assert_eq!(row_task("- [x] done"), "done");
        assert_eq!(row_task("no box"), "no box");
        assert_eq!(row_task("- [ ]x"), "- [ ]x");
    }

    #[test]
    fn pull_after_takes_agent_rows_and_epics_gated_on_the_row_and_holds_a_later_release_back() {
        let board = json::parse(
            r#"{"projects":[{"project":"p","version":"1"}],
                "rows":[
                  {"id":"a","state":"open","owner":"agent","tags":["after/x"],"raw":"- [ ] one","project":"p"},
                  {"id":"b","state":"open","owner":"human","tags":["after/x"],"project":"p"},
                  {"id":"c","state":"open","owner":"human","type":"epic","tags":["after/x"],"text":"epic","project":"p"},
                  {"id":"d","state":"done","owner":"agent","tags":["after/x"],"project":"p"},
                  {"id":"e","state":"open","owner":"agent","tags":["after/y"],"project":"p"}],
                "waiting":[
                  {"id":"w1","state":"open","owner":"agent","tags":["after/x"],"project":"p","version":"1"},
                  {"id":"w2","state":"open","owner":"agent","tags":["after/x"],"project":"p","version":"2"}]}"#,
        )
        .unwrap();
        let keys: Vec<String> = after_rows(&board, "x")
            .iter()
            .map(|r| r.str_at("key").to_string())
            .collect();
        assert_eq!(keys, ["a", "c", "w1"]);
        assert_eq!(after_rows(&board, "x")[0].str_at("raw"), "- [ ] one");
        assert_eq!(after_rows(&board, "x")[1].str_at("raw"), "epic");
    }

    #[test]
    fn a_wake_refused_once_is_refused_after_it_without_asking_again() {
        let mut pass = Pass {
            wake_refused: "waits: 3 wakes this hour".into(),
            ..Pass::default()
        };
        assert!(!wake_take(&mut pass, "restore", "c1"));
        assert_eq!(pass.wake_refused, "waits: 3 wakes this hour");
    }

    #[test]
    fn a_lost_record_the_walk_never_read_keeps_it_owed_until_every_record_was_walked() {
        // ar-3601: a lab record that appeared while the walk ran was not in it, so the owed marker stays.
        let dir = std::env::temp_dir().join(format!("unwalked-lost-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (hub, lab) = (dir.join("hub.lost.json"), dir.join("lab.lost.json"));
        fs::write(&hub, "{}").unwrap();
        fs::write(&lab, "{}").unwrap();
        fs::write(dir.join(".restore-owed"), "").unwrap();
        assert!(unwalked_lost(&dir, std::slice::from_ref(&hub)));
        assert!(!unwalked_lost(&dir, &[hub, lab]));
        // negative control: no panes dir is nothing owed
        assert!(!unwalked_lost(&dir.join("gone"), &[]));
        fs::remove_dir_all(&dir).unwrap();
    }

    // P239d: fill_op kept its judge's exit and reason in fields settle never read, so a judge budget stop
    // settled NOOP and a failed judge named no reason (fleet_dispatch_run_part6.bats).
    #[test]
    fn a_fill_lands_its_judges_exit_and_reason_in_the_run_settle_reads() {
        let mut pass = Pass::default();
        let text =
            ["1", "0", "", "", "", "75", "stopped at its budget", "", ""].join(&US.to_string());
        fill_land(&mut pass, &text);
        assert_eq!(pass.run.judge_rc, Some(fleet_base::EX_TEMPFAIL));
        assert_eq!(pass.run.judge_why, "stopped at its budget");
        let args = fill_args(&pass, "fill-day", "s", &[], &[]);
        let at = args.iter().position(|a| a == "--judge-rc").unwrap();
        assert_eq!(args[at + 1], "75");
        // negative control: a fill whose judge did not run leaves the run's judge unset
        let mut idle = Pass::default();
        fill_land(&mut idle, &["1", "0"].join(&US.to_string()));
        assert_eq!((idle.run.judge_rc, idle.run.judge_why.as_str()), (None, ""));
        assert_eq!(fill_args(&idle, "fill-day", "s", &[], &[])[at + 1], "");
    }
}
