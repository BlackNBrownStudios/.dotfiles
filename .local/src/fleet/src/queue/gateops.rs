//! The store ops of the gate verb and the gate writers (gate.rs, writers.rs): what the bash wrappers in
//! lib/holds.sh call. Each reads the hold world the wrapper passes (`cli::HOLD_WORLD`).
//!
//! Exit: 0 done (the answer on stdout); 1 the op's own no; 2 release-waiting or held-tasks could not read
//! the board; 3 `gate` found a gate not clear; 64 a call or
//! a refusal the op prints as `agent-queue: <why>`.

use super::board::NOTES;
use super::cli::{hold_world, only_world as only, EX_NO};
use super::{gate, waiting, writers};
use crate::call::Call;
use std::io::Write;

/// The gate ops, each with the flags it reads beyond the hold world.
const OPS: [(&str, &[&str]); 15] = [
    ("gate", &["--json", "--all"]),
    ("pending-gates", &["--keep-after", "--own-pr-set"]),
    ("add-gates", &["--rows-filed"]),
    ("start-gate", &[]),
    ("hold-reason", &[]),
    ("dispatch-held", &[]),
    ("start-at-add", &[]),
    ("check-after", &[]),
    ("check-tags", &["--slug", "--own-pr-set", "--board-gate"]),
    ("waits-on", &[]),
    ("waits-turn", &[]),
    ("gate-row", &[]),
    ("outbox-filed", &[]),
    ("release-waiting", &["--dry-run"]),
    ("held-tasks", &[]),
];

/// The usage a missing word names.
fn word<'a>(c: &'a Call, i: usize, what: &str) -> Result<&'a str, String> {
    c.word(i, what)
}

fn out(s: &str) {
    let _ = std::io::stdout().lock().write_all(s.as_bytes());
}

fn op_gate(c: &Call) -> Result<i32, String> {
    let usage = "usage: agent-queue gate [--json] (--all | <tag>...)";
    let all = c.flag("--all").is_some();
    if (c.words.is_empty() && !all) || c.words.iter().any(|t| t.starts_with('-')) {
        return Err(usage.into());
    }
    let w = hold_world(c)?;
    let (lines, rc) = gate::verb(&w, all, &c.words)?;
    let json = c.flag("--json").is_some();
    let mut o = String::new();
    for l in &lines {
        o.push_str(&if json { l.json() } else { l.text() });
        o.push('\n');
    }
    out(&o);
    Ok(rc)
}

fn pending<'a>(
    c: &'a Call,
    slug: &'a str,
    after: &'a str,
    tags: &'a str,
    chain: &'a str,
    verb: &'a str,
) -> writers::Pending<'a> {
    writers::Pending {
        slug,
        after,
        tags,
        chain,
        verb,
        keep_after: c.flag("--keep-after").unwrap_or(""),
        own_pr_set: c.flag("--own-pr-set").unwrap_or(""),
    }
}

/// `pending-gates <slug> <after> <tags> <chain> <verb>`: the board gate tags, with no newline.
fn op_pending_gates(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let g = |i, n| word(c, i, n);
    let p = pending(
        c,
        g(0, "a slug")?,
        g(1, "after")?,
        g(2, "tags")?,
        g(3, "a chain")?,
        g(4, "a verb")?,
    );
    out(&writers::pending_gates(&w, &p)?);
    Ok(0)
}

/// `add-gates <slug> <after> <tags>`: `items\x1frows\x1fhold\x1e`.
fn op_add_gates(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let g = writers::add_gates(
        &w,
        word(c, 0, "a slug")?,
        word(c, 1, "after")?,
        word(c, 2, "tags")?,
        c.flag("--rows-filed").unwrap_or(""),
    )?;
    out(&format!("{}\x1f{}\x1f{}\x1e", g.items, g.rows, g.hold));
    Ok(0)
}

/// `start-gate <slug> <after> <tags> <verb> <fix> [<item file>]`.
fn op_start_gate(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let g = |i, n| word(c, i, n);
    writers::start_gate(
        &w,
        g(0, "a slug")?,
        g(1, "after")?,
        g(2, "tags")?,
        g(3, "a verb")?,
        g(4, "a fix")?,
        c.words.get(5).map_or("", String::as_str),
    )?;
    Ok(0)
}

fn op_hold_reason(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let why = writers::hold_reason(&w, word(c, 0, "an item file")?);
    if !why.is_empty() {
        println!("{why}");
    }
    Ok(0)
}

fn op_dispatch_held(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    Ok(match writers::dispatch_held(&w, word(c, 0, "slugs")?) {
        Some(m) => {
            eprintln!("{m}");
            0
        }
        None => EX_NO,
    })
}

/// `start-at-add <file> <slug> <priority>`: writers::start_at_add, its outcome said; exit 0.
fn op_start_at_add(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    writers::start_at_add(
        &w,
        word(c, 0, "an item file")?,
        word(c, 1, "a slug")?,
        word(c, 2, "a priority")?,
    );
    Ok(0)
}

fn op_check_after(c: &Call) -> Result<i32, String> {
    let dir = std::path::PathBuf::from(c.need("--dir")?);
    writers::check_after(
        &dir,
        word(c, 0, "slugs")?,
        c.words.get(1).map_or("", String::as_str),
    )?;
    Ok(0)
}

fn op_waits_on(c: &Call) -> Result<i32, String> {
    Ok(i32::from(!writers::waits_on(
        word(c, 0, "an item file")?,
        word(c, 1, "a slug")?,
    )))
}

fn op_waits_turn(c: &Call) -> Result<i32, String> {
    Ok(
        match writers::waits_turn(word(c, 0, "a slug")?, word(c, 1, "a priority")?) {
            Some(m) => {
                println!("{m}");
                0
            }
            None => EX_NO,
        },
    )
}

/// `gate-row <row> <profile> <lane> <tag>...`: the command to run by hand on stdout; exit 1 when notes
/// did not take the tags.
fn op_gate_row(c: &Call) -> Result<i32, String> {
    let (row, prof, lane) = (
        word(c, 0, "a row")?,
        word(c, 1, "a profile")?,
        word(c, 2, "a lane")?,
    );
    let (hint, ok) = writers::gate_row(row, prof, lane, &c.words[3..]);
    println!("{hint}");
    Ok(if ok { 0 } else { EX_NO })
}

fn op_outbox_filed(c: &Call) -> Result<i32, String> {
    let usage = "usage: agent-queue outbox-filed <slug> <board>:<id> [profile=<p>] [blocker=yes]";
    let (Some(slug), Some(reference)) = (c.words.first(), c.words.get(1)) else {
        return Err(usage.into());
    };
    let (mut prof, mut blocker) = ("", false);
    for a in &c.words[2..] {
        if a == "blocker=yes" {
            blocker = true;
            continue;
        }
        match a.strip_prefix("profile=").filter(|p| !p.is_empty()) {
            Some(p) => prof = p,
            None => return Err(usage.into()),
        }
    }
    let valid = slug
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !slug.is_empty();
    let (a, b) = reference.split_once(':').unwrap_or(("", ""));
    if a.is_empty() || b.is_empty() || !valid {
        return Err(usage.into());
    }
    let f = writers::outbox_filed(slug, reference, prof, blocker)?;
    for m in &f.moved {
        println!("{m}");
    }
    for m in &f.failed {
        eprintln!("{m}");
    }
    Ok(i32::from(!f.failed.is_empty()))
}

/// `check-tags <tags> [--slug S --own-pr-set P] [--board-gate]` and the hold world: exit 1 with the
/// refusal on stderr for a hold tag the queue could not read. `--own-pr-set`: the PRs the same `set`
/// writes, which join the item's own.
fn op_check_tags(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let slug = c.flag("--slug");
    let own = match slug {
        Some(s) => gate::own_prs(&w.dir, s, c.flag("--own-pr-set").unwrap_or(""))?,
        None => String::new(),
    };
    match gate::check_tags(
        &w,
        c.word(0, "tags")?,
        slug,
        &own,
        c.flag("--board-gate").is_some(),
    ) {
        Ok(()) => Ok(0),
        Err(m) => {
            eprintln!("agent-queue: {m}");
            Ok(EX_NO)
        }
    }
}

/// Prints what a waiting op said; its exit.
fn said(s: waiting::Said) -> i32 {
    for l in &s.out {
        println!("{l}");
    }
    for l in &s.err {
        eprintln!("{l}");
    }
    s.rc
}

/// `release-waiting [--dry-run]`: waiting::release over the live board.
fn op_release_waiting(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    Ok(said(waiting::release(
        &w,
        NOTES,
        &[],
        c.flag("--dry-run").is_some(),
    )))
}

/// `held-tasks`: waiting::held_tasks over the live board.
fn op_held_tasks(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    Ok(said(waiting::held_tasks(&w, NOTES, &[])))
}

/// The op `c` names, none when it is not a gate op.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    let (_, own) = OPS.iter().find(|(o, _)| *o == c.op)?;
    if let Err(e) = only(c, own) {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "gate" => op_gate(c),
        "pending-gates" => op_pending_gates(c),
        "add-gates" => op_add_gates(c),
        "start-gate" => op_start_gate(c),
        "hold-reason" => op_hold_reason(c),
        "dispatch-held" => op_dispatch_held(c),
        "start-at-add" => op_start_at_add(c),
        "check-after" => op_check_after(c),
        "check-tags" => op_check_tags(c),
        "waits-on" => op_waits_on(c),
        "waits-turn" => op_waits_turn(c),
        "gate-row" => op_gate_row(c),
        "outbox-filed" => op_outbox_filed(c),
        "release-waiting" => op_release_waiting(c),
        "held-tasks" => op_held_tasks(c),
        _ => return None,
    })
}
