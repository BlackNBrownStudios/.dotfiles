//! An item's brief carried onto the board row it is linked to.

use super::planscan::is_mark;
use super::story::{board_feed, feed_row, last_line, merged, row_brief, Notes, Said};
use fleet_base::json::Value;

/// brief_to_row: an item linked to a row already filed carries its task onto it: each line of its brief the
/// row's details lack goes on as a detail line, after the row's own (ar-3159). A brief under a mark line lacks
/// what is not under that mark: a goal the row had before is not the phase's. Warns, never stops.
pub fn brief_to_row(n: &dyn Notes, project: &str, prof: &str, id: &str, task: &str) -> Said {
    let mut said = Said::default();
    let Some(row) = board_feed(n, id).and_then(|f| feed_row(&f, project, id)) else {
        said.err.push(format!(
            "agent-queue: row {id} on {project} was not read, so the item's task is not on it"
        ));
        return said;
    };
    let brief = row_brief(&row.at("text").text(), task);
    let details: Vec<&str> = row
        .at("details")
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let has = match brief.lines().find(|l| is_mark(l)) {
        Some(mark) => match details.iter().rposition(|d| *d == mark) {
            Some(i) => &details[i..],
            None => &[],
        },
        None => &details[..],
    };
    let add: Vec<String> = brief
        .trim_end_matches('\n')
        .split('\n')
        .filter(|l| !l.trim().is_empty() && !has.contains(l))
        .map(|l| format!("--detail={l}"))
        .collect();
    if add.is_empty() {
        return said;
    }
    let mut args = vec!["ptask", project, "--owner", "agent", "edit", id];
    args.extend(add.iter().map(String::as_str));
    let (rc, out) = merged(n, prof, &args);
    if rc != 0 {
        said.err.push(format!(
            "agent-queue: row {id} on {project} did not take the item's task: {}",
            last_line(&out)
        ));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::super::planscan::taken_mark;
    use super::super::storytest::Fake;
    use super::*;

    #[test]
    fn a_linked_item_adds_the_brief_lines_its_row_lacks() {
        let feed = r#"{"rows":[{"id":"ar-7","project":"ar","state":"open","text":"Do X","details":["kept line"]}]}"#;
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        let s = brief_to_row(
            &n,
            "ar",
            "home",
            "ar-7",
            "Do X\nkept line\n\n  \nnew line\nlast",
        );
        assert!(s.err.is_empty(), "{:?}", s.err);
        assert!(n.saw("home|ptask ar --owner agent edit ar-7 --detail=new line --detail=last"));
        assert_eq!(n.count("--detail=kept line"), 0);
        // Under a mark the brief goes on whole, and once.
        let mark = taken_mark(&[]);
        let brief = format!("{mark}\nPhase 2 of the plan /p.md: y\nkept line");
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        brief_to_row(&n, "ar", "home", "ar-7", &brief);
        assert!(
            n.saw("of the plan /p.md: y --detail=kept line"),
            "{:?}",
            n.calls
        );
        let lines = brief.replace('\n', r#"",""#);
        let held = feed.replace("kept line", &format!(r#"kept line","{lines}"#));
        let n = Fake::new(&[("board --json --id ar-7", 0, held.as_str())]);
        brief_to_row(&n, "ar", "home", "ar-7", &brief);
        assert!(!n.saw("edit"), "{:?}", n.calls);
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        brief_to_row(&n, "ar", "home", "ar-7", "Do X\nkept line");
        assert!(!n.saw("edit"), "nothing missing, nothing written");
        let n = Fake::new(&[("board --json --id ar-7", 0, feed), ("edit", 2, "no\nbad")]);
        assert_eq!(
            brief_to_row(&n, "ar", "home", "ar-7", "z\nnew").err,
            ["agent-queue: row ar-7 on ar did not take the item's task: bad"]
        );
        let n = Fake::new(&[("board --json --id ar-7", 1, "")]);
        assert_eq!(
            brief_to_row(&n, "ar", "home", "ar-7", "z").err,
            ["agent-queue: row ar-7 on ar was not read, so the item's task is not on it"]
        );
    }
}
