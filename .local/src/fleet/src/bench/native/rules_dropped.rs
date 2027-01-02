//! The clauses that left the register (RULES_DROPPED, one JSON line each: `source`, `anchor`, `verdict`,
//! `reason`) and are still loaded with no verdict on record. A line is open when its anchor is still in
//! its source and its verdict is `open` (or absent), or is `check` or `judgment` with an empty reason. A
//! verdict spelled `Open` or `open ` and a line with no anchor are errors, not settled.
//!
//! `rules --dropped` reports them: one `source<TAB>anchor` line each, then `dropped_open=N`. A ledger that
//! is not there, or a source that is not here, is an error: a count of 0 must mean nothing is open, never
//! that nothing was read (ar-13468). Exit 0 with lines open, 2 on a read error.
//!
//! `rules --check` fails on them (`problems`), and on a `review` row of RULES_BASE_REGISTER (the register a
//! PR started from; empty for no comparison) that is gone from the register with its anchor still in its
//! source and no ledger line (ar-13473). A row whose `rule` text is still on a row of the same source was
//! re-anchored, not dropped. CI has only the two dotfiles checkouts, so a source not here is said by name
//! and skipped. `~` in a source is RULES_DROPPED_HOME, where CI links its checkouts.

use super::{conf, io};
use crate::bench::board;
use crate::bench::rules::{home_sub, text_or_empty};
use crate::bench::rules_source::Sources;
use fleet_base::json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Clauses still in their source, as (source, anchor), and the sources that are not here.
#[derive(Default)]
struct Found {
    held: Vec<(String, String)>,
    absent: BTreeSet<String>,
}

/// The rows of a JSON-lines file that must be there: an unread file is never an empty one.
fn rows_of(path: &Path) -> Result<Vec<Value>, String> {
    if !agent_core::files::nonempty(path) {
        return Err(format!("{} is missing or empty", path.display()));
    }
    board::values(path)
}

fn key(row: &Value) -> Result<(String, String), String> {
    Ok((text_or_empty(row, "source")?, text_or_empty(row, "anchor")?))
}

/// Which of `rows` still have their anchor in their source.
fn still_held(rows: &[Value], home: &str, sources: &mut Sources) -> Result<Found, String> {
    let mut found = Found::default();
    for (row, held) in rows.iter().zip(sources.anchored(rows, home)?) {
        let (source, anchor) = key(row)?;
        match held {
            Some(true) => found.held.push((source, anchor)),
            Some(false) => {}
            None => {
                found.absent.insert(source);
            }
        }
    }
    Ok(found)
}

/// Whether a ledger line has its verdict; an error when the line is malformed.
fn settled(row: &Value) -> Result<bool, String> {
    let (source, anchor) = key(row)?;
    let verdict = text_or_empty(row, "verdict")?;
    let plain = verdict.trim().to_lowercase();
    if ["open", "check", "judgment"].contains(&plain.as_str()) && plain != verdict {
        return Err(format!(
            "{source}: verdict {verdict:?} is not spelled as written"
        ));
    }
    if anchor.is_empty() {
        return Err(format!("{source}: a line with no anchor"));
    }
    Ok(match verdict.as_str() {
        "" | "open" => false,
        "check" | "judgment" => !text_or_empty(row, "reason")?.trim().is_empty(),
        _ => true,
    })
}

/// The ledger's open lines, in ledger order, and every source of the ledger that is not here.
fn open_lines(ledger: &[Value], home: &str, sources: &mut Sources) -> Result<Found, String> {
    let mut unsettled = BTreeSet::new();
    for row in ledger {
        if !settled(row)? {
            unsettled.insert(key(row)?);
        }
    }
    let mut found = still_held(ledger, home, sources)?;
    // remove, not contains: a clause with two lines is listed once
    found.held.retain(|k| unsettled.remove(k));
    Ok(found)
}

/// The `review` rows of `base` that `register` no longer has and `ledger` has no line for.
fn unrecorded(
    base: &[Value],
    register: &[Value],
    ledger: &[Value],
    home: &str,
    sources: &mut Sources,
) -> Result<Found, String> {
    let known = register
        .iter()
        .chain(ledger)
        .map(key)
        .collect::<Result<BTreeSet<_>, _>>()?;
    let rule =
        |r: &Value| Ok::<_, String>((text_or_empty(r, "source")?, text_or_empty(r, "rule")?));
    let rules = register
        .iter()
        .map(rule)
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut gone = Vec::new();
    for row in base {
        let (source, text) = rule(row)?;
        let reanchored = !text.is_empty() && rules.contains(&(source, text));
        if text_or_empty(row, "enforced_by")? == "review"
            && !known.contains(&key(row)?)
            && !reanchored
        {
            gone.push(row.clone());
        }
    }
    still_held(&gone, home, sources)
}

/// What the register is held against beside its own rows.
pub(super) struct Record {
    /// The ledger file, as the lines name it.
    pub(super) at: PathBuf,
    pub(super) ledger: Vec<Value>,
    /// The register a PR started from, None for no comparison.
    pub(super) base: Option<Vec<Value>>,
    /// What `~` is in a source.
    pub(super) home: String,
}

/// The ledger and the base register. None on a machine without the private overlay (no register and no
/// base): nothing to hold.
pub(super) fn record(register: &[Value]) -> Result<Option<Record>, String> {
    let base = conf::get("RULES_BASE_REGISTER");
    if register.is_empty() && base.is_empty() {
        return Ok(None);
    }
    let at = PathBuf::from(conf::get("RULES_DROPPED"));
    let ledger = rows_of(&at)?;
    let base = (!base.is_empty()).then(|| rows_of(Path::new(&base)));
    Ok(Some(Record {
        at,
        ledger,
        base: base.transpose()?,
        home: conf::get("RULES_DROPPED_HOME"),
    }))
}

/// What `rules --check` fails on here. Each source not on this machine is named on stderr.
pub(super) fn problems(
    register: &[Value],
    rec: &Record,
    sources: &mut Sources,
) -> Result<Vec<String>, String> {
    let base = rec.base.as_deref().unwrap_or_default();
    let open = open_lines(&rec.ledger, &rec.home, sources)?;
    let gone = unrecorded(base, register, &rec.ledger, &rec.home, sources)?;
    let at = rec.at.display();
    let mut out = Vec::new();
    for (source, anchor) in open.held {
        out.push(format!("dropped: {source}: {anchor}: still in its source with no settled verdict in {at}; give its line a verdict and a reason"));
    }
    for (source, anchor) in gone.held {
        out.push(format!("dropped: {source}: {anchor}: its review row left the register and the text is still in its source; add its line, with a verdict and a reason, to {at}"));
    }
    let absent: BTreeSet<String> = open.absent.into_iter().chain(gone.absent).collect();
    for source in absent {
        fleet_base::stream::err_line(&format!(
            "rules --check: dropped clauses of {source} skipped: not checked out here"
        ));
    }
    Ok(out)
}

/// `--dropped`'s lines.
fn listed(ledger: &Path, home: &str) -> Result<Vec<String>, String> {
    let open = open_lines(&rows_of(ledger)?, home, &mut Sources::default())?;
    if let Some(source) = open.absent.first() {
        return Err(format!("{} is not a file here", home_sub(source, home)));
    }
    let line = |(s, a): &(String, String)| format!("{}\t{a}", home_sub(s, home));
    Ok(open.held.iter().map(line).collect())
}

pub(super) fn verb() -> i32 {
    let ledger = conf::get("RULES_DROPPED");
    match listed(Path::new(&ledger), &conf::get("RULES_DROPPED_HOME")) {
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
        let open = listed(&ledger, &home).expect("read");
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
            assert!(listed(&ledger, &home).is_err());
        }
    }

    #[test]
    fn a_missing_ledger_or_source_is_an_error_never_zero() {
        let d = Scratch::new("dropped-missing");
        let home = d.0.display().to_string();
        assert!(listed(&d.0.join("none.jsonl"), &home).is_err());
        let ledger = d.0.join("l.jsonl");
        let gone = d.0.join("gone.md").display().to_string();
        std::fs::write(
            &ledger,
            format!(
                "{{\"source\":\"{gone}\",\"anchor\":\"x\",\"verdict\":\"open\",\"reason\":\"\"}}\n"
            ),
        )
        .expect("ledger");
        assert!(listed(&ledger, &home).is_err());
    }
}
