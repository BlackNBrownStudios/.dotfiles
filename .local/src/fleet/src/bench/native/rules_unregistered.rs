//! The rules the register never heard of: a rule line of a source it reads that no register row and no
//! line of the ledger (RULES_DROPPED) anchors. Each counts as a rule no check holds (`prose_only`,
//! `unregistered`), and `rules` and `rules --check` name it: a rule added to a file with no row used to
//! leave the count where it was (ar-13502).
//!
//! A source is any `.md` file a row or a ledger line names. Its rule lines are its list items, one rule
//! a line (standards.md), and in a global file (RULES_GLOBAL_SOURCES) its paragraphs too. Any other
//! file's paragraphs, and every heading, table, fence, comment and frontmatter, are not read as rules.
//! A list item that is no rule gets a ledger line that says so, once.
//!
//! A PR (RULES_BASE_REGISTER) is held to the sources of the repo its ledger is in: a rule another repo
//! merged is not its to settle, and this machine's own read names that one. A source not here is skipped,
//! as its rows read `absent`.

use super::rules_dropped::Record;
use crate::bench::rules::{home_sub, text_or_empty};
use crate::bench::rules_source::{self, Sources};
use fleet_base::json::Value;
use std::collections::BTreeMap;

/// The text after a list marker (`-`, `*`, `+`, `1.`), None for a line that is no list item.
fn item(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = match digits {
        0 => t.strip_prefix(['-', '*', '+']),
        n => t[n..].strip_prefix(['.', ')']),
    }?;
    Some(rest.strip_prefix(' ')?.trim()).filter(|r| !r.is_empty())
}

/// A paragraph's line: it starts at the margin and is no heading, table, comment or rule.
fn paragraph(line: &str) -> bool {
    !line.trim().is_empty()
        && !line.starts_with([' ', '\t', '#', '|'])
        && !line.starts_with("<!--")
        && !line.starts_with("---")
}

/// The rule lines of a source's text.
fn rule_lines(text: &str, global: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut front = text.starts_with("---\n");
    let mut fence: Option<&str> = None;
    for l in text.lines().skip(usize::from(front)) {
        let t = l.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|m| t.starts_with(m));
        if front {
            front = l != "---";
        } else if fence.is_some() {
            if mark == fence {
                fence = None;
            }
        } else if mark.is_some() {
            fence = mark;
        } else if item(l).is_some() || (global && paragraph(l)) {
            out.push(l);
        }
    }
    out
}

/// Each unregistered rule line, as (source, its text), by source and in file order.
pub(super) fn found(
    register: &[Value],
    rec: &Record,
    globals: &str,
    sources: &mut Sources,
) -> Result<Vec<(String, String)>, String> {
    // a `review` row the PR dropped is rules_dropped.rs's line, not a second one here; a dropped row that
    // named a check is nobody's line but this one
    let mut base = Vec::new();
    for row in rec.base.iter().flatten() {
        if text_or_empty(row, "enforced_by")? == "review" {
            base.push(row);
        }
    }
    let mut known: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in register.iter().chain(&rec.ledger).chain(base) {
        let source = text_or_empty(row, "source")?;
        let anchor = rules_source::anchor(row)?;
        if source.ends_with(".md") {
            let anchors = known.entry(source).or_default();
            // an empty anchor is in every line
            anchors.extend(Some(anchor).filter(|a| !a.is_empty()));
        }
    }
    let globals: Vec<String> = globals.split(':').map(|g| home_sub(g, &rec.home)).collect();
    let ours = rec
        .base
        .is_some()
        .then(|| rules_source::checkout(&rec.at.to_string_lossy()));
    let mut out = Vec::new();
    for (source, anchors) in known {
        let path = home_sub(&source, &rec.home);
        if ours
            .as_ref()
            .is_some_and(|o| *o != rules_source::checkout(&path))
        {
            continue;
        }
        let text = sources.text(&path)?.unwrap_or_default();
        for l in rule_lines(text, globals.contains(&path)) {
            if !anchors.iter().any(|a| l.contains(a.as_str())) {
                out.push((source.clone(), item(l).unwrap_or(l).to_string()));
            }
        }
    }
    Ok(out)
}

/// The line `rules` and `--check` print for each.
pub(super) fn problems(found: &[(String, String)], rec: &Record) -> Vec<String> {
    let at = rec.at.display();
    found
        .iter()
        .map(|(source, rule)| format!("unregistered: {source}: {rule}: no register row and no verdict; add a row that names its check, or a line with a verdict and a reason to {at}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;
    use fleet_base::test_util::Scratch;
    use std::path::Path;

    const TEXT: &str = "---\npaths:\n  - \"a/**\"\n---\n# Head\nA paragraph.\n- One rule.\n  1. Two rule.\n| - | x |\n```\n- code\n~~~\n- still code\n```\n-not an item\n* Three rule.\n- \n";

    #[test]
    fn a_rule_line_is_a_list_item_and_in_a_global_file_a_paragraph_too() {
        assert_eq!(
            rule_lines(TEXT, false),
            ["- One rule.", "  1. Two rule.", "* Three rule."]
        );
        assert_eq!(rule_lines(TEXT, true)[..2], ["A paragraph.", "- One rule."]);
    }

    fn row(source: &Path, anchor: &str) -> Value {
        json::parse(&format!(
            r#"{{"source":"{}","anchor":"{anchor}","enforced_by":"review"}}"#,
            source.display()
        ))
        .expect("row")
    }

    fn rules_of(register: &[Value], rec: &Record, globals: &str) -> Vec<String> {
        let found = found(register, rec, globals, &mut Sources::default()).expect("found");
        found.into_iter().map(|(_, rule)| rule).collect()
    }

    #[test]
    fn a_rule_with_no_row_and_no_verdict_is_found_and_a_settled_one_is_not() {
        let d = Scratch::new("unregistered");
        let src = d.0.join("r.md");
        std::fs::write(
            &src,
            "- Has a row.\n- Has a verdict.\n- Has none.\nProse.\n",
        )
        .expect("md");
        let rec = Record {
            at: d.0.join("l.jsonl"),
            ledger: vec![row(&src, "a verdict"), row(&d.0.join("gone.md"), "x")],
            base: None,
            home: d.0.display().to_string(),
        };
        let register = [row(&src, "a row"), row(&src, "")];
        assert_eq!(rules_of(&register, &rec, ""), ["Has none."]);
        let globals = "~/other.md:~/r.md";
        assert_eq!(rules_of(&register, &rec, globals), ["Has none.", "Prose."]);
    }

    #[test]
    fn a_pr_is_held_to_its_own_repo_and_a_row_it_dropped_is_not_named_twice() {
        let d = Scratch::new("unregistered-pr");
        for repo in ["ours", "theirs"] {
            let at = d.0.join(repo);
            std::fs::create_dir(&at).expect("dir");
            std::fs::write(at.join("r.md"), format!("- Seen.\n- New in {repo}.\n")).expect("md");
            let done = fleet_base::output(
                std::process::Command::new("git")
                    .args(["init", "-q"])
                    .arg(&at),
            );
            assert!(done.expect("git").status.success());
        }
        let (ours, theirs) = (d.0.join("ours/r.md"), d.0.join("theirs/r.md"));
        let mut rec = Record {
            at: d.0.join("ours/l.jsonl"),
            ledger: vec![row(&theirs, "Seen")],
            base: Some(vec![row(&ours, "Seen")]),
            home: d.0.display().to_string(),
        };
        assert_eq!(rules_of(&[], &rec, ""), ["New in ours."]);
        // NEGATIVE CONTROL: a dropped row that named a check has no line in rules_dropped.rs
        let held = row(&ours, "Seen").to_json().replace("review", "hook:h");
        rec.base = Some(vec![json::parse(&held).expect("row")]);
        rec.ledger.push(row(&ours, "New in"));
        assert_eq!(rules_of(&[], &rec, ""), ["Seen."]);
        rec.ledger.pop();
        rec.base = None;
        rec.ledger.push(row(&ours, "Seen"));
        assert_eq!(rules_of(&[], &rec, ""), ["New in ours.", "New in theirs."]);
    }
}
