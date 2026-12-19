//! A row's first reads (`super::super::row`), each one `\x1f`-separated line:
//! - `row-waits --gates G --conf F --close-self SID --wait J --snap S --panel P --idle-min N
//!   --logs L -- PLAN STATUS DOING HOST SID OJOB TRANSCRIPT CWD CPID IDLE TARGET`: plan, inplan
//!   (each 0 or 1), the open job, the detached gate (probes::detached_gate, empty for none) and
//!   the idle minutes the bucket reads (probes::gate_log_idle). The row's processes are read
//!   only when a wait needs them, from the pass's /proc snapshot at prefix S, or a worker's wait
//!   J in their place; P is the local agent-panel rows' file, N FLEET_IDLE_MIN, L FLEET_GATE_LOGS.
//! - `row-asks --cache C --asks R --host H -- TARGET PANE HOST SID ME STARTED`: item, own asks,
//!   ask ids (comma list), asks, heavy (0 or 1) and parked, over the pass inputs in C (row::AskPass).
//! - `row-item` (a pass op, plus `--canary RE --prs P`) `-- ITEM SLUGS SID ME`, the row's queue
//!   lines on stdin and session_prs' JSON in P: rel, slug, row, by, carried, landers, canary and landed.

use super::super::row::{self, AskPass, AskRow, ItemRow, WaitRow};
use super::super::{probes, waits};
use super::{file_text, need, now, only, pass_with, stdin_text, words};
use crate::call::{emit, Call};
use std::cell::OnceCell;
use std::path::Path;

pub(super) fn op(c: &Call) -> Result<i32, String> {
    let line = match c.op.as_str() {
        "row-waits" => waits_line(c)?,
        "row-asks" => asks_line(c)?,
        _ => item_line(c)?,
    };
    emit(line.join("\x1f"));
    Ok(0)
}

fn bit(b: bool) -> String {
    if b { "1" } else { "0" }.into()
}

fn waits_line(c: &Call) -> Result<Vec<String>, String> {
    only(
        c,
        &[
            "--gates",
            "--conf",
            "--close-self",
            "--wait",
            "--snap",
            "--panel",
            "--idle-min",
            "--logs",
        ],
    )?;
    let wd = words::<11>(c)?;
    let [plan, status, doing, host, sid, ojob, tx, cwd, cpid, _, _] = wd;
    let (gates, conf, wait) = (need(c, "--gates")?, need(c, "--conf")?, need(c, "--wait")?);
    let local = host == "-";
    let r = WaitRow {
        plan: plan == "1",
        status,
        doing,
        local,
        me: local && sid == need(c, "--close-self")?,
        listed: !wait.is_empty(),
        ojob,
    };
    // A worker's row with no wait has no processes here: its cwd is a path on the worker.
    let snap = need(c, "--snap")?;
    let found = OnceCell::new();
    let live = || {
        *found.get_or_init(|| {
            let procs = if local || !wait.is_empty() {
                probes::session_procs(snap, cwd, cpid, wait)
            } else {
                Vec::new()
            };
            waits::live_wait(&procs, gates, conf)
        })
    };
    let w = row::row_waits(
        &r,
        live,
        || waits::watched_gate(tx, gates, Some(cwd).filter(|d| !d.is_empty())),
        || waits::self_wait(if cpid.is_empty() { "0" } else { cpid }),
    );
    let [ojob, detached, bidle] = gate_cells(c, &wd, &w.ojob, live)?;
    Ok(vec![bit(w.plan), bit(w.inplan), ojob, detached, bidle])
}

/// The open job past a detached gate, that gate's kind (empty for none) and the idle minutes
/// the bucket reads, from the row's words and the open job row_waits found.
fn gate_cells(
    c: &Call,
    wd: &[&str; 11],
    ojob: &str,
    live: impl FnOnce() -> Option<&'static str>,
) -> Result<[String; 3], String> {
    let [_, status, _, host, _, _, tx, cwd, _, idle, target] = *wd;
    let num = |what: &str, v: &str| {
        v.parse::<i64>()
            .map_err(|_| format!("row-waits: {what} {v:?} is not a number"))
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let k = probes::Knobs {
        idle_min: num("--idle-min", need(c, "--idle-min")?)?,
        logs: need(c, "--logs")?,
        conf: need(c, "--conf")?,
        panel: need(c, "--panel")?,
        home: &home,
        now: now(),
    };
    let p = probes::Row {
        local: host == "-",
        status,
        ojob,
        cwd,
        target,
        idle: num("IDLE", idle)?,
        tx,
        wait: need(c, "--wait")?,
    };
    let detached = probes::detached_gate(&p, &k, live);
    let ojob = detached.unwrap_or(ojob);
    let p = match detached {
        Some(_) => probes::Row {
            status: "detached",
            ojob,
            ..p
        },
        None => p,
    };
    let bidle = probes::gate_log_idle(&p, &k);
    Ok([
        ojob.to_string(),
        detached.unwrap_or("").to_string(),
        bidle.to_string(),
    ])
}

fn asks_line(c: &Call) -> Result<Vec<String>, String> {
    only(c, &["--cache", "--asks", "--host"])?;
    let [target, pane, host, sid, me, started] = words::<6>(c)?;
    let home = std::env::var("HOME").unwrap_or_default();
    let p = AskPass::read(Path::new(need(c, "--cache")?));
    let r = AskRow {
        target,
        pane,
        local: host == "-",
        sid,
        me,
        started,
    };
    let a = row::row_asks(
        &p,
        &r,
        Path::new(need(c, "--asks")?),
        need(c, "--host")?,
        &home,
    );
    let n = a.ids.len();
    Ok(vec![
        a.item,
        a.own.to_string(),
        a.ids.join(","),
        n.to_string(),
        bit(a.heavy),
        a.parked.to_string(),
    ])
}

fn item_line(c: &Call) -> Result<Vec<String>, String> {
    let p = pass_with(c, &["--canary", "--prs"])?;
    let [item, slugs, sid, me] = words::<4>(c)?;
    let r = ItemRow {
        item,
        slugs,
        sid,
        me,
    };
    let prs = file_text(c, "--prs")?;
    let f = row::row_item(&p, &stdin_text(c)?, &prs, &r, need(c, "--canary")?, now());
    Ok(vec![
        f.rel, f.slug, f.row, f.by, f.carried, f.landers, f.canary, f.landed,
    ])
}

#[cfg(test)]
mod tests {
    use super::super::{run, EX_USAGE};

    fn run_line(line: &str) -> i32 {
        run(&line.split(' ').map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_row_reads_take_their_words_and_refuse_a_short_row() {
        let waits = "row-waits --gates g --conf /no/conf --close-self s --wait x --snap /no/snap \
            --panel /no/panel --idle-min 20 --logs l --";
        assert_eq!(run_line(&format!("{waits} 0 idle - - s - - - 0 5 t")), 0);
        assert_eq!(run_line(&format!("{waits} 0 idle - - s - - - 0")), EX_USAGE);
        assert_eq!(
            run_line(&format!("{waits} 0 idle - - s - - - 0 x t")),
            EX_USAGE
        );
        let asks = "row-asks --cache /no/cache --asks /no/asks --host h --";
        assert_eq!(run_line(&format!("{asks} hub/s:1 %1 - sid hub:s -")), 0);
        assert_eq!(run_line(&format!("{asks} hub/s:1 %1")), EX_USAGE);
        assert_eq!(
            run_line("row-item --canary x -- - - s m"),
            EX_USAGE,
            "a pass op needs the pass"
        );
    }
}
