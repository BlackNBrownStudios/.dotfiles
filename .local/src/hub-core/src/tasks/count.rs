//! The Board heading's count, one sentence for both surfaces (agent-web's `count`, hub-tui's
//! heading): the rows under the chip in force, named by it, and on the default chip the rows the
//! same search holds on `done`. The default chip is the open rows, so a finished row a search or
//! an epic's `N open / M done` link names is never lost without a word.

use crate::display::fmt::counted;
use crate::table::Chip;

/// `89 rows on open, 31 on done`, `5 rows on epics`, `1 row on done`. `state` is the view's
/// (empty is the default chip), `chips` its counts under the same search, `shown` the rows matched.
pub fn words(state: &str, chips: &[Chip], shown: usize) -> String {
    let on = if state.is_empty() {
        chips.first().map_or("", |c| c.name)
    } else {
        state
    };
    let mut out = format!("{} on {on}", counted(shown, "row"));
    let done = chips.iter().find(|c| c.name == "done").map_or(0, |c| c.n);
    if state.is_empty() && done > 0 {
        out.push_str(&format!(", {done} on done"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(name: &'static str, n: usize) -> Chip {
        Chip {
            name,
            n,
            tone: None,
            means: None,
        }
    }

    #[test]
    fn the_default_chip_says_what_waits_on_done_and_any_other_chip_names_itself() {
        let chips = [chip("open", 89), chip("epics", 5), chip("done", 31)];
        assert_eq!(words("", &chips, 89), "89 rows on open, 31 on done");
        assert_eq!(words("epics", &chips, 5), "5 rows on epics");
        assert_eq!(words("done", &chips, 1), "1 row on done");
        let none_done = [chip("open", 0), chip("done", 0)];
        assert_eq!(words("", &none_done, 0), "0 rows on open", "no `0 on done`");
    }
}
