//! The Board heading's count, one sentence for both surfaces (agent-web's `count`, hub-tui's
//! heading): the rows under the chip in force, named by it, and on a chip of open tasks (`mine`,
//! `agents`, `in progress`, ...) the rows the same search holds on `done`, so a finished row a
//! search names is never lost without a word. `X of Y rows` counted closed rows and epics in Y.

use crate::table::Chip;
use agent_core::fmt::counted;

/// The name the Tasks list gives its first chip: it lists every stage, closed rows too.
pub const EVERY_TASK: &str = "every task";

/// `89 rows on agents, 31 on done`, `5 rows on epics`, `1 row on done`. `state` is the view's
/// (empty is the default chip), `chips` its counts under the same search, `shown` the rows matched.
pub fn words(state: &str, chips: &[Chip], shown: usize) -> String {
    let on = if state.is_empty() {
        chips.first().map_or("", |c| &*c.state)
    } else {
        state
    };
    let mut out = format!("{} on {on}", counted(shown, "row"));
    let done = chips.iter().find(|c| c.state == "done").map_or(0, |c| c.n);
    // `all` and `every task` list the closed rows themselves and `epics` lists no task, so none
    // points at `done`.
    if done > 0 && !matches!(on, "done" | "all" | "epics" | EVERY_TASK) {
        out.push_str(&format!(", {done} on done"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(name: &'static str, n: usize) -> Chip {
        Chip {
            state: name.into(),
            n,
            tone: None,
            means: None,
        }
    }

    #[test]
    fn a_chip_of_open_tasks_says_what_waits_on_done_and_any_other_chip_names_itself() {
        let chips = [
            chip("mine", 12),
            chip("agents", 89),
            chip("epics", 5),
            chip("all", 132),
            chip("done", 31),
        ];
        assert_eq!(words("", &chips, 12), "12 rows on mine, 31 on done");
        assert_eq!(words("agents", &chips, 89), "89 rows on agents, 31 on done");
        assert_eq!(words("epics", &chips, 5), "5 rows on epics");
        assert_eq!(words("all", &chips, 132), "132 rows on all");
        assert_eq!(words("done", &chips, 1), "1 row on done");
        let every = [chip(EVERY_TASK, 48), chip("done", 16)];
        assert_eq!(words("", &every, 48), "48 rows on every task");
        let none_done = [chip("mine", 0), chip("done", 0)];
        assert_eq!(words("", &none_done, 0), "0 rows on mine", "no `0 on done`");
    }
}
