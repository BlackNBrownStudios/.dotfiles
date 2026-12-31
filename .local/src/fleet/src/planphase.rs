//! A new phase for a plan's `## Phases` checklist (plans.rs parses it): where its line goes, its number, and
//! the text of the one that takes a loose row.

use crate::plans::space;
use fleet_base::json::Value;

/// `text` with `- [ ] <phase>` after the last line of its `## Phases` section that is not blank, so no
/// phase moves (a chain in the queue carries `phases: <position>`); None with no such section. Each line
/// ends in a newline, a last one with none too.
pub fn phase_appended(text: &str, phase: &str) -> Option<String> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = match text.is_empty() {
        true => Vec::new(),
        false => body.split('\n').collect(),
    };
    let start = lines.iter().position(|l| {
        l.strip_prefix("## Phases")
            .is_some_and(|r| r.is_empty() || r.starts_with(space))
    })?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.starts_with("## "))
        .map_or(lines.len(), |i| start + 1 + i);
    let at = (start + 1..end)
        .rev()
        .find(|&i| !lines[i].chars().all(space))
        .unwrap_or(start);
    let mut out = String::with_capacity(text.len() + phase.len() + 8);
    for (i, l) in lines.iter().enumerate() {
        out.push_str(l);
        out.push('\n');
        if i == at {
            out.push_str("- [ ] ");
            out.push_str(phase);
            out.push('\n');
        }
    }
    Some(out)
}

/// The number after the highest phase number of a checklist ([`crate::plans::phase_list`]), for a new `P<n>` line: a
/// sub-phase like 3a counts by its digits.
pub fn next_label(list: &[Value]) -> u64 {
    list.iter()
        .filter_map(|p| {
            let n = p.at("n").text();
            let d = n.len() - n.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            n[..d].parse::<u64>().ok()
        })
        .max()
        .unwrap_or(0)
        + 1
}

/// The checklist text of the phase that takes a loose row: `P<n> close out <row>: <title> (takes <row>)
/// (independent)`. agent-queue add --plan ranks and closes the row by the takes marker
/// (queue/plan.rs close_out_row); (independent) waits on --after alone, since a row whose own #after names
/// a later close-out phase closed a cycle with a serial chain (ar-10183).
pub fn loose_phase_text(n: u64, row: &str, title: &str) -> String {
    format!("P{n} close out {row}: {title} (takes {row}) (independent)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plans::phase_list_text;

    #[test]
    fn a_phase_goes_after_the_last_line_of_the_phases_section() {
        let t = "# Plan\n\n## Phases\n\n- [x] P1 one\n\n## Results\nr\n";
        assert_eq!(
            phase_appended(t, "P2 two").unwrap(),
            "# Plan\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n\n## Results\nr\n"
        );
        // a backslash is kept, one line, and the file keeps its blank last line
        let t = "# Plan\n\n## Phases\n\n- [x] P1 one\n\n";
        let out = phase_appended(t, r"P2 close out ar-1: C:\new\temp (takes ar-1)").unwrap();
        assert!(out.contains("\n- [ ] P2 close out ar-1: C:\\new\\temp (takes ar-1)\n"));
        assert_eq!(out.lines().count(), 7);
        // an empty section takes it under its heading; a last line with no newline gets one
        assert_eq!(
            phase_appended("## Phases", "P1 a").unwrap(),
            "## Phases\n- [ ] P1 a\n"
        );
        // NEGATIVE CONTROL: no Phases section, nothing to add to; a longer heading is another section
        assert_eq!(
            phase_appended("# Plan\n\n## Notes\n- [ ] x\n", "P1 a"),
            None
        );
        assert_eq!(phase_appended("## Phasesx\n", "P1 a"), None);
    }

    #[test]
    fn the_next_label_follows_the_highest_phase_number() {
        let list = phase_list_text("## Phases\n- [x] P1 one\n- [ ] P3a sub\n- [ ] P2 two\n");
        assert_eq!(next_label(&list), 4);
        assert_eq!(next_label(&[]), 1);
        assert_eq!(
            loose_phase_text(4, "ar-9", "fix(x): y"),
            "P4 close out ar-9: fix(x): y (takes ar-9) (independent)"
        );
        assert_eq!(
            crate::queue::plan::close_out_row(&loose_phase_text(4, "ar-9", "t")),
            Some("ar-9")
        );
    }
}
