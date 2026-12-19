//! A row's first reads (`super::super::row`), each one `\x1f`-separated line:
//! - `row-waits --gates G --conf F --close-self SID --wait J --procs P -- PLAN STATUS DOING HOST
//!   SID OJOB TRANSCRIPT CWD CPID`: plan, inplan (each 0 or 1) and the open job. P holds the
//!   row's processes as `pid<TAB>args` lines, read before the op starts (proc_lines); J is a
//!   worker's wait, read in their place.
//! - `row-asks --cache C --asks R --host H -- TARGET PANE HOST SID ME STARTED`: item, own asks,
//!   ask ids (comma list), asks, heavy (0 or 1) and parked, over the pass inputs in C (row::AskPass).
//! - `row-item` (a pass op, plus `--canary RE --prs P`) `-- ITEM SLUGS SID ME`, the row's queue
//!   lines on stdin and session_prs' JSON in P: rel, slug, row, by, carried, landers, canary and landed.

use super::super::row::{self, AskPass, AskRow, ItemRow, WaitRow};
use super::super::waits;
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
        &["--gates", "--conf", "--close-self", "--wait", "--procs"],
    )?;
    let [plan, status, doing, host, sid, ojob, tx, cwd, cpid] = words::<9>(c)?;
    let (gates, conf) = (need(c, "--gates")?, need(c, "--conf")?);
    let local = host == "-";
    let procs = waits::wait_procs(&file_text(c, "--procs")?, need(c, "--wait")?);
    let r = WaitRow {
        plan: plan == "1",
        status,
        doing,
        local,
        me: local && sid == need(c, "--close-self")?,
        listed: !need(c, "--wait")?.is_empty(),
        ojob,
    };
    let found = OnceCell::new();
    let w = row::row_waits(
        &r,
        || *found.get_or_init(|| waits::live_wait(&procs, gates, conf)),
        || waits::watched_gate(tx, gates, Some(cwd).filter(|d| !d.is_empty())),
        || waits::self_wait(if cpid.is_empty() { "0" } else { cpid }),
    );
    Ok(vec![bit(w.plan), bit(w.inplan), w.ojob])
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
        let waits =
            "row-waits --gates g --conf /no/conf --close-self s --wait x --procs /dev/null --";
        assert_eq!(run_line(&format!("{waits} 0 idle - - s - - - 0")), 0);
        assert_eq!(run_line(&format!("{waits} 0 idle - - s - -")), EX_USAGE);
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
