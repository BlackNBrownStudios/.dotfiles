//! `rules --dropped`: the clauses that left the register (RULES_DROPPED, one JSON line each: `source`,
//! `anchor`, `verdict`, `reason`) and are still loaded with no verdict on record. A line is open when
//! its anchor is still in its source and its verdict is `open` (or absent), or is `check` or `judgment`
//! with an empty reason. One `source<TAB>anchor` line each, then `dropped_open=N`. A ledger that is not
//! there, or a source that is not here, is an error: a count of 0 must mean nothing is open, never
//! that nothing was read (ar-13468). A verdict spelled `Open` or `open ` and a line with no anchor are
//! errors too, not settled. The count is a report: exit 0 with lines open, 2 on a read error.

use super::{conf, io};
use crate::bench::rules::{home_sub, text_or_empty};
use crate::bench::{board, rules_source};
use std::path::Path;

/// The `source<TAB>anchor` of each open line of `ledger`, in ledger order.
fn open_lines(ledger: &Path, home: &str) -> Result<Vec<String>, String> {
    if !agent_core::files::nonempty(ledger) {
        return Err(format!("{} is missing or empty", ledger.display()));
    }
    let rows = board::values(ledger)?;
    let held = rules_source::anchored(&rows, home)?;
    let mut open = Vec::new();
    for (row, held) in rows.iter().zip(held) {
        let source = text_or_empty(row, "source")?;
        let held = held.ok_or_else(|| format!("{source} is not a file here"))?;
        let verdict = text_or_empty(row, "verdict")?;
        if ["open", "check", "judgment"].contains(&verdict.trim().to_lowercase().as_str())
            && !["open", "check", "judgment"].contains(&verdict.as_str())
        {
            return Err(format!(
                "{source}: verdict {verdict:?} is not spelled as written"
            ));
        }
        if text_or_empty(row, "anchor")?.is_empty() {
            return Err(format!("{source}: a line with no anchor"));
        }
        let settled = match verdict.as_str() {
            "" | "open" => false,
            "check" | "judgment" => !text_or_empty(row, "reason")?.trim().is_empty(),
            _ => true,
        };
        if held && !settled {
            let anchor = text_or_empty(row, "anchor")?;
            open.push(format!("{}\t{anchor}", home_sub(&source, home)));
        }
    }
    Ok(open)
}

pub(super) fn verb() -> i32 {
    let ledger = conf::get("RULES_DROPPED");
    match open_lines(Path::new(&ledger), &conf::home()) {
        Ok(lines) => {
            for l in &lines {
                io::say(l);
            }
            io::say(&format!("dropped_open={}", lines.len()));
            0
        }
        Err(e) => {
            io::say(&format!("rules --dropped: {e}"));
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn an_open_clause_still_in_its_source_is_listed_and_a_gone_or_reasoned_one_is_not() {
        let d = Scratch::new("dropped");
        let home = d.0.display().to_string();
        let src = d.0.join("rules.md");
        std::fs::write(&src, "keep this line\nsecond clause\nthird clause\n").expect("source");
        let s = src.display();
        let row = |anchor: &str, verdict: &str, reason: &str| {
            format!("{{\"source\":\"{s}\",\"anchor\":\"{anchor}\",\"verdict\":\"{verdict}\",\"reason\":\"{reason}\"}}\n")
        };
        let ledger = d.0.join("dropped.jsonl");
        let body = [
            row("keep this line", "open", ""),
            row("removed from the file", "open", ""),
            row("second clause", "check", "a test holds it"),
            row("third clause", "judgment", ""),
            row("keep", "drop", ""),
        ]
        .concat();
        std::fs::write(&ledger, body).expect("ledger");
        let open = open_lines(&ledger, &home).expect("read");
        assert_eq!(
            open,
            vec![format!("{s}\tkeep this line"), format!("{s}\tthird clause")]
        );
    }

    #[test]
    fn a_misspelled_verdict_or_empty_anchor_is_an_error() {
        let d = Scratch::new("dropped-bad");
        let home = d.0.display().to_string();
        let src = d.0.join("r.md");
        std::fs::write(&src, "x\n").expect("source");
        let ledger = d.0.join("l.jsonl");
        for (anchor, verdict) in [("x", "Open"), ("", "open")] {
            std::fs::write(
                &ledger,
                format!(
                    "{{\"source\":\"{}\",\"anchor\":\"{anchor}\",\"verdict\":\"{verdict}\"}}\n",
                    src.display()
                ),
            )
            .expect("ledger");
            assert!(open_lines(&ledger, &home).is_err());
        }
    }

    #[test]
    fn a_missing_ledger_or_source_is_an_error_never_zero() {
        let d = Scratch::new("dropped-missing");
        let home = d.0.display().to_string();
        assert!(open_lines(&d.0.join("none.jsonl"), &home).is_err());
        let ledger = d.0.join("l.jsonl");
        let gone = d.0.join("gone.md").display().to_string();
        std::fs::write(
            &ledger,
            format!(
                "{{\"source\":\"{gone}\",\"anchor\":\"x\",\"verdict\":\"open\",\"reason\":\"\"}}\n"
            ),
        )
        .expect("ledger");
        assert!(open_lines(&ledger, &home).is_err());
    }
}
