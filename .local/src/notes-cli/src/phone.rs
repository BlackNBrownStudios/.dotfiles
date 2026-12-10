//! `notes phone`: the daily note's phone section (`## Phone` by default, `Profile::phone_heading`),
//! a checkbox list the phone adds to and ticks off. This module is its only writer, so the
//! section keeps one shape: `- [ ] <text>` lines, nothing else.
//!
//! - `list [--json]`        today's items; `--json` is `{date, path, items:[{uid, text, done}]}`
//! - `add <text>`           append `- [ ] <text>`; the heading is created on the first add
//! - `done|undo|rm --exact <text>`   tick, untick or delete the item whose text is exactly `<text>`
//! - `edit --exact <text> <new>`     rename it, keeping its box state
//!
//! `uid` is `md::fnv1a` of the item text, so a client can name an item it read without holding
//! the file. A verb matches by text only: when the line changed since it was read, nothing
//! matches, the note is not written and the verb exits 3 ([`EXIT_NOT_FOUND`]). Single-line verbs
//! have no lost-update window, so that miss is the whole conflict check. Every verb holds the
//! phone flock around its read and write, so two phone verbs started together both land. `notes
//! today` and an editor save do not take it, so a write that races one of those is not covered.
//!
//! `notes today` carries the open lines to the next day's note (`daily::create_note`) and
//! `notes doctor` checks the section's shape ([`doctor_findings`]).

use crate::config::Profile;
use crate::daily;
use crate::md;
use agent_core::cli::Logger;
use anyhow::{bail, Result};
use chrono::Local;
use clap::Subcommand;
use std::fs;

/// The exit code of a verb whose `--exact` line is not in the section: the line changed after it
/// was read, or never was there. A caller maps it to a 409.
pub const EXIT_NOT_FOUND: i32 = 3;

#[derive(Subcommand)]
pub enum Cmd {
    /// Today's items (`uid<TAB>x or space<TAB>text`; `--json`: `{date, path, items:[{uid, text, done}]}`)
    List {
        #[arg(long)]
        json: bool,
    },
    /// Append `- [ ] <text>` under the heading, creating it on first use
    Add {
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Tick the item whose text is exactly `--exact`; exit 3 when no item has that text
    Done {
        #[arg(long, allow_hyphen_values = true)]
        exact: String,
    },
    /// Untick the item whose text is exactly `--exact`; exit 3 when no item has that text
    Undo {
        #[arg(long, allow_hyphen_values = true)]
        exact: String,
    },
    /// Delete the item whose text is exactly `--exact`; exit 3 when no item has that text
    Rm {
        #[arg(long, allow_hyphen_values = true)]
        exact: String,
    },
    /// Rename the item whose text is exactly `--exact`, keeping its box; exit 3 when none matches
    Edit {
        #[arg(long, allow_hyphen_values = true)]
        exact: String,
        /// The new text
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true)]
        text: Vec<String>,
    },
}

/// One checkbox line of the section.
#[derive(Debug, PartialEq)]
pub(crate) struct Item {
    pub uid: String,
    pub text: String,
    pub done: bool,
}

/// What a verb does to the section.
enum Op<'a> {
    Add(&'a str),
    Done(&'a str),
    Undo(&'a str),
    Rm(&'a str),
    Edit(&'a str, &'a str),
}

/// What [`apply`] did, for the verb's one-line report.
#[derive(Debug, PartialEq)]
enum Outcome {
    Wrote(String),
    /// The note already says what the verb asked for, so it is not rewritten.
    Already(String),
    /// No item has the `--exact` text.
    Missing,
    /// `edit` would give an item the text another item already has.
    Taken,
}

/// The text of a checkbox line: what follows `- [?]`, whitespace runs collapsed as a verb's
/// `--exact` is, so what `list` gives is what a verb matches even for a hand-spaced line.
fn text_of(line: &str) -> String {
    let rest = line.trim_start().strip_prefix("- [").unwrap_or("");
    one_line(
        rest.get(rest.find(']').map_or(0, |i| i + 1)..)
            .unwrap_or(""),
    )
}

fn line_of(done: bool, text: &str) -> String {
    format!("- [{}] {text}", if done { 'x' } else { ' ' })
}

/// The section's checkbox lines, in order.
pub(crate) fn items(content: &str, heading: &str) -> Vec<Item> {
    md::capture(content, heading)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| md::is_task(l))
        .map(|l| Item {
            uid: md::fnv1a(&text_of(l)),
            text: text_of(l),
            done: md::is_checked(l),
        })
        .collect()
}

/// What `doctor` reports about a note's section: a line that is no checkbox, and an item that
/// appears twice (`--exact` could not tell the two apart). Empty for a clean or missing section.
pub(crate) fn doctor_findings(content: &str, heading: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lines = md::capture(content, heading).unwrap_or_default();
    let stray = lines
        .iter()
        .filter(|l| {
            let t = l.trim();
            !(t.is_empty() || md::is_task(l) || (t.starts_with("<!--") && t.ends_with("-->")))
        })
        .count();
    if stray > 0 {
        out.push(format!("{stray} line(s) that are not checkboxes"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut dup: Vec<String> = Vec::new();
    for it in items(content, heading) {
        if !seen.insert(it.text.clone()) && !dup.contains(&it.text) {
            dup.push(it.text);
        }
    }
    if !dup.is_empty() {
        out.push(format!("duplicate item(s): {}", dup.join(", ")));
    }
    out
}

/// A one-line item: whitespace runs collapsed, so a pasted newline cannot add a second line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where a new `## heading` section goes: above `## Focus` (the daily note's last section, which
/// the backlog footer follows), else above the footer rule, else at the end.
fn new_section_at(lines: &[&str]) -> usize {
    let focus = lines.iter().position(|l| {
        l.strip_prefix("## ")
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("Focus"))
    });
    focus
        .or_else(|| (0..lines.len()).find(|&i| md::is_footer_rule(lines, i)))
        .unwrap_or(lines.len())
}

fn join(mut out: Vec<String>, ends_nl: bool) -> String {
    let mut s = std::mem::take(&mut out).join("\n");
    if ends_nl && !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Pure core of every verb: `content` with `op` applied under `## heading`, and what happened.
/// The content comes back unchanged for [`Outcome::Already`] and [`Outcome::Missing`].
fn apply(content: &str, heading: &str, op: &Op) -> (String, Outcome) {
    let lines: Vec<&str> = content.lines().collect();
    let ends_nl = content.ends_with('\n');
    let mut out: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
    let span = md::section_span(&lines, heading);
    let at = |text: &str| {
        span.clone().and_then(|s| {
            s.into_iter()
                .find(|&i| md::is_task(lines[i]) && text_of(lines[i]) == text)
        })
    };
    match op {
        Op::Add(text) => {
            let line = line_of(false, text);
            if let Some(i) = at(text) {
                // Adding what is ticked opens it again: a second line would be one `--exact` cannot reach.
                if !md::is_checked(lines[i]) {
                    return (content.to_string(), Outcome::Already(line));
                }
                out[i] = md::set_checkbox(lines[i], ' ');
                return (join(out, ends_nl), Outcome::Wrote(line));
            }
            match &span {
                Some(s) => {
                    let last = (s.start..s.end)
                        .rev()
                        .find(|&i| !lines[i].trim().is_empty());
                    out.insert(last.map_or(s.start, |i| i + 1), line.clone());
                }
                None => {
                    let i = new_section_at(&lines);
                    let mut block = vec![format!("## {heading}"), line.clone(), String::new()];
                    if i == lines.len() && lines.last().is_some_and(|l| !l.trim().is_empty()) {
                        block.insert(0, String::new());
                    }
                    out.splice(i..i, block);
                }
            }
            (join(out, ends_nl), Outcome::Wrote(line))
        }
        Op::Done(text) | Op::Undo(text) => {
            let want_done = matches!(op, Op::Done(_));
            let Some(i) = at(text) else {
                return (content.to_string(), Outcome::Missing);
            };
            let line = line_of(want_done, text);
            if md::is_checked(lines[i]) == want_done {
                return (content.to_string(), Outcome::Already(line));
            }
            out[i] = md::set_checkbox(lines[i], if want_done { 'x' } else { ' ' });
            (join(out, ends_nl), Outcome::Wrote(line))
        }
        Op::Rm(text) => {
            let Some(i) = at(text) else {
                return (content.to_string(), Outcome::Missing);
            };
            let gone = out.remove(i);
            (join(out, ends_nl), Outcome::Wrote(gone))
        }
        Op::Edit(text, new) => {
            let Some(i) = at(text) else {
                return (content.to_string(), Outcome::Missing);
            };
            let line = line_of(md::is_checked(lines[i]), new);
            if text == new {
                return (content.to_string(), Outcome::Already(line));
            }
            if at(new).is_some() {
                return (content.to_string(), Outcome::Taken);
            }
            let indent = &lines[i][..lines[i].len() - lines[i].trim_start().len()];
            out[i] = format!("{indent}{line}");
            (join(out, ends_nl), Outcome::Wrote(line))
        }
    }
}

/// `notes phone <verb>`.
pub fn run(p: &Profile, log: &Logger, cmd: Option<Cmd>) -> Result<i32> {
    match cmd.unwrap_or(Cmd::List { json: false }) {
        Cmd::List { json } => list(p, json),
        Cmd::Add { text } => write(p, log, &Op::Add(&checked_text(&text.join(" "))?)),
        Cmd::Done { exact } => write(p, log, &Op::Done(&one_line(&exact))),
        Cmd::Undo { exact } => write(p, log, &Op::Undo(&one_line(&exact))),
        Cmd::Rm { exact } => write(p, log, &Op::Rm(&one_line(&exact))),
        Cmd::Edit { exact, text } => write(
            p,
            log,
            &Op::Edit(&one_line(&exact), &checked_text(&text.join(" "))?),
        ),
    }
}

fn checked_text(text: &str) -> Result<String> {
    let t = one_line(text);
    if t.is_empty() {
        bail!("nothing to add (provide the item's text)");
    }
    Ok(t)
}

fn list(p: &Profile, json: bool) -> Result<i32> {
    let note = daily::today_path(p);
    let content = fs::read_to_string(&note).unwrap_or_default();
    let items = items(&content, &p.phone_heading);
    if json {
        let rows: Vec<_> = items
            .iter()
            .map(|i| serde_json::json!({"uid": i.uid, "text": i.text, "done": i.done}))
            .collect();
        println!(
            "{}",
            serde_json::json!({
                "date": Local::now().date_naive().format("%Y-%m-%d").to_string(),
                "path": note.display().to_string(),
                "items": rows,
            })
        );
    } else {
        for i in &items {
            println!("{}\t{}\t{}", i.uid, if i.done { 'x' } else { ' ' }, i.text);
        }
    }
    Ok(0)
}

fn write(p: &Profile, log: &Logger, op: &Op) -> Result<i32> {
    // Held across the note's creation too, so two first adds of the day make one note.
    let _lock = md::lock_file(&p.state_dir.join("phone.lock"))?;
    let note = daily::today_path(p);
    if !note.exists() {
        if matches!(op, Op::Add(_)) {
            daily::run(p, log)?;
        } else {
            eprintln!("no phone item in {}: no note today", note.display());
            return Ok(EXIT_NOT_FOUND);
        }
    }
    let content = fs::read_to_string(&note)?;
    match apply(&content, &p.phone_heading, op) {
        (_, Outcome::Missing) => {
            eprintln!(
                "no `## {}` item with that exact text in {}",
                p.phone_heading,
                note.display()
            );
            Ok(EXIT_NOT_FOUND)
        }
        (_, Outcome::Taken) => {
            eprintln!(
                "another item already has the new text in {}",
                note.display()
            );
            Ok(EXIT_NOT_FOUND)
        }
        (_, Outcome::Already(line)) => {
            println!("{line}");
            Ok(0)
        }
        (new, Outcome::Wrote(line)) => {
            md::write_atomic(&note, &new)?;
            log.info("phone", &format!("{} in {}", line, note.display()));
            println!("{line}");
            Ok(0)
        }
    }
}

/// The open lines of the previous note's section, as they are: what `notes today` carries. A
/// ticked line stays in the note it was ticked in, and prose and a repeat are not items.
fn carried(prev: &str, heading: &str) -> Vec<String> {
    let mut keep: Vec<String> = Vec::new();
    for l in md::section_lines(prev, heading).unwrap_or_default() {
        if md::is_open_task(&l) && !keep.contains(&l) {
            keep.push(l);
        }
    }
    keep
}

/// The section a new note opens with, or nothing when no line carried (`add` creates the
/// heading on first use).
pub(crate) fn carry_block(prev: &str, heading: &str) -> String {
    let lines = carried(prev, heading);
    if lines.is_empty() {
        return String::new();
    }
    format!("## {heading}\n{}\n\n", lines.join("\n"))
}

#[cfg(test)]
mod tests;
