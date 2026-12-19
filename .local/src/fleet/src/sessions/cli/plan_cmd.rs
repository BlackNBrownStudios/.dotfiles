//! The plan ops of a row: `plan-pointer` (`crate::plans::pointer`) and `plan-items`
//! (`super::super::plan_items`), the open phases of its plan the queue's items hold.

use super::super::plan_items::{self, Row};
use super::{only, pass_of, stdin_text, words};
use crate::call::{emit, Call};

/// `plan-pointer -- FILE` or, a pass op, `plan-items -- PLAN LIST OWN MINE SID TARGET` with the
/// phase list on stdin; each prints nothing when it has nothing to say.
pub(super) fn op(c: &Call) -> Result<i32, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let cell = if c.op == "plan-pointer" {
        only(c, &[])?;
        let [file] = words::<1>(c)?;
        crate::plans::pointer(file, &home).map_or(String::new(), |(plan, n)| format!("{plan}\t{n}"))
    } else {
        let p = pass_of(c)?;
        let [plan, list, own, mine, sid, target] = words(c)?;
        let row = Row {
            plan,
            list,
            own,
            mine,
            sid,
            target,
        };
        plan_items::plan_items(&p, &row, &stdin_text(c)?, &home)
    };
    if !cell.is_empty() {
        emit(cell);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::super::{run, EX_USAGE};

    fn run_line(line: &str) -> i32 {
        run(&line.split(' ').map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_plan_reads_take_their_words_and_refuse_a_short_row() {
        assert_eq!(run_line("plan-pointer -- /no/such.md"), 0);
        assert_eq!(run_line("plan-pointer --cache c -- /x.md"), EX_USAGE);
        let short = "plan-items --cache /no/cache -- p l o m s";
        assert_eq!(run_line(short), EX_USAGE, "five words, not six");
    }
}
