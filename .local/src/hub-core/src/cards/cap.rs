//! A drawn card's row cap (`Card::drawn`), split from cards.rs at its file cap.

use super::*;

/// Keeps `n` rows across `lists`, worst first (red, then amber and no data, then green; list order
/// within a level), with the last list's first row always among them, since the last list is the
/// card's verdict (Queue's Flow). Each kept row stays in its own list and place, a list left with
/// none is dropped. Returns how many rows were left off.
pub(super) fn cap(lists: &mut Vec<Rows>, n: usize) -> usize {
    let rank = |l: Level| match l {
        Level::Red => 0,
        Level::Warn | Level::Nodata => 1,
        Level::Ok => 2,
    };
    // Every row as (level rank, list, place), worst first, then the verdict row moved to the front.
    let mut at: Vec<(usize, usize, usize)> = lists
        .iter()
        .enumerate()
        .flat_map(|(i, l)| {
            l.rows
                .iter()
                .enumerate()
                .map(move |(j, f)| (rank(f.level), i, j))
        })
        .collect();
    at.sort_unstable();
    let verdict = lists.len().checked_sub(1);
    if let Some(v) = at.iter().position(|a| Some(a.1) == verdict && a.2 == 0) {
        let row = at.remove(v);
        at.insert(0, row);
    }
    let keep: HashSet<(usize, usize)> = at.iter().take(n).map(|&(_, i, j)| (i, j)).collect();
    for (i, l) in lists.iter_mut().enumerate() {
        let mut j = 0;
        l.rows.retain(|_| {
            j += 1;
            keep.contains(&(i, j - 1))
        });
    }
    lists.retain(|l| !l.rows.is_empty());
    at.len().saturating_sub(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drawn card keeps `ROWS_SHOWN` rows: the verdict list's first, then the worst, each in its
    /// own list and place, and counts the rest, so one long card no longer sets a grid row's height.
    #[test]
    fn a_drawn_card_keeps_three_rows_worst_first_with_the_verdict_and_counts_the_rest() {
        let row = |text: &str, level| First {
            text: Shown::name(text),
            sub: Shown::default(),
            level,
            link: None,
        };
        let list = |head: &str, rows: Vec<First>| Rows {
            head: Shown::name(head),
            rows,
        };
        let mut c = Card::new("queue", "Queue", "items");
        c.lists = vec![
            list(
                "Running",
                vec![
                    row("r1", Level::Ok),
                    row("r2", Level::Ok),
                    row("r3", Level::Warn),
                ],
            ),
            list("On a PR", vec![row("p1", Level::Ok), row("p2", Level::Ok)]),
            list("Up next", vec![row("u1", Level::Ok)]),
            list("Flow", vec![row("f1", Level::Ok)]),
        ];
        let d = c.clone().drawn();
        let kept: Vec<(&str, Vec<&str>)> = d
            .lists
            .iter()
            .map(|l| {
                (
                    l.head.text(),
                    l.rows.iter().map(|f| f.text.text()).collect(),
                )
            })
            .collect();
        assert_eq!(
            kept,
            [("Running", vec!["r1", "r3"]), ("Flow", vec!["f1"])],
            "the green verdict, the amber row, then the first green; a list with none kept is gone"
        );
        assert_eq!(d.more, 4);
        // Negative control: under the cap nothing is cut and nothing is counted.
        c.lists.truncate(1);
        let d = c.drawn();
        assert_eq!(d.lists[0].rows.len(), 3);
        assert_eq!(d.more, 0);
    }
}
