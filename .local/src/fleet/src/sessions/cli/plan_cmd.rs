//! The plan op of a row: `plan-items` (`super::super::plan_items`), the open phases of its plan the queue's items hold.

use super::super::plan_items::{self, Row};
use super::{pass_of, words};
use crate::call::{emit, Call};

/// `plan-items -- PLAN LIST OWN MINE SID TARGET`, a pass op, with the phase list on stdin; it prints
/// nothing when it has nothing to say.
pub(super) fn op(c: &Call) -> Result<i32, String> {
    let home = std::env::var("HOME").unwrap_or_default();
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
    let cell = plan_items::plan_items(&p, &row, &c.stdin_text()?, &home);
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
    fn the_plan_read_takes_its_words_and_refuses_a_short_row() {
        let short = "plan-items --cache /no/cache -- p l o m s";
        assert_eq!(run_line(short), EX_USAGE, "five words, not six");
    }
}
