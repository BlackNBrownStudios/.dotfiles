//! The store ops of the gate verb and the gate writers: `gate`, `outbox-filed`, `pending-gates`,
//! `add-gates`, `board-gates`, `check-tags`, `check-after`, `start-gate`, `hold-reason`, `waits-on`,
//! `waits-turn`, `dispatch-held` and `gate-row`. The bash entry's one-line wrappers (lib/holds.sh)
//! call them with the hold world's flags, then `--` and the verb's own arguments as words. A refusal
//! is exit 1 with `agent-queue: <why>` on stderr, as the bash `die` was; the gate verb's own
//! answer for a gate that is not clear is exit 3.

use super::cli::{hold_world, EX_NO};
use super::{gate, hold, writers};
use crate::call::Call;

/// The exit of a gate that is not clear (the gate verb's, as the bash verb's).
const EX_NOT_CLEAR: i32 = 3; // mechanism: the exit contract of `agent-queue gate`

const GATE_USAGE: &str = "usage: agent-queue gate [--json] (--all | <tag>...)";

/// A refusal: the message, and the exit that says no.
fn refuse(why: &str) -> Result<i32, String> {
    eprintln!("agent-queue: {why}");
    Ok(EX_NO)
}

fn notes(c: &Call) -> &str {
    c.flag("--notes-bin").unwrap_or("notes")
}

/// `gate [--json] (--all | <tag>...)`: one line a tag; exit 0 when every gate is clear, else 3.
fn op_gate(c: &Call) -> Result<i32, String> {
    let (mut json, mut all, mut tags) = (false, false, Vec::new());
    for a in &c.words {
        match a.as_str() {
            "--json" => json = true,
            "--all" => all = true,
            x if x.len() > 1 && x.starts_with('-') => return refuse(GATE_USAGE),
            x => tags.push(x.to_string()),
        }
    }
    if !all && tags.is_empty() {
        return refuse(GATE_USAGE);
    }
    let w = hold_world(c)?;
    let mut g = gate::Gate::new(&w, notes(c), all);
    if all {
        match g.board_tags() {
            Ok(t) => tags.extend(t),
            Err(e) => return refuse(&e),
        }
    }
    let lines = g.lines(&tags);
    for l in &lines {
        println!("{}", if json { l.json() } else { l.text() });
    }
    Ok(if lines.iter().any(gate::Line::blocks) {
        EX_NOT_CLEAR
    } else {
        0
    })
}

/// `outbox-filed <slug> <board>:<id> [profile=<p>]`: the rows moved, a line each.
fn op_outbox_filed(c: &Call) -> Result<i32, String> {
    let usage = "usage: agent-queue outbox-filed <slug> <board>:<id> [profile=<p>]";
    let (Some(slug), Some(r)) = (c.words.first(), c.words.get(1)) else {
        return refuse(usage);
    };
    let mut profile = "";
    for a in &c.words[2..] {
        match a.strip_prefix("profile=").filter(|p| !p.is_empty()) {
            Some(p) => profile = p,
            None => return refuse(usage),
        }
    }
    let ref_ok = r
        .char_indices()
        .any(|(i, ch)| ch == ':' && i > 0 && i + 1 < r.len());
    let slug_ok = !slug.is_empty()
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !ref_ok || !slug_ok {
        return refuse(usage);
    }
    match writers::outbox_filed(notes(c), slug, r, profile) {
        Ok(ok) => Ok(if ok { 0 } else { EX_NO }),
        Err(e) => refuse(&e),
    }
}

/// A writer over the world the call names, its settings the bash entry's.
fn writer<'a>(c: &Call, w: &'a hold::World) -> writers::Writer<'a> {
    let mut wr = writers::Writer::new(w);
    let flag = |k: &str| c.flag(k).unwrap_or("").to_string();
    wr.keep_after = flag("--keep-after");
    wr.own_pr_set = flag("--own-pr-set");
    wr.rows_filed = flag("--rows-filed");
    wr
}

/// A word, empty for none: the verbs pass a header value that may be empty.
fn word(c: &Call, i: usize) -> &str {
    c.words.get(i).map_or("", String::as_str)
}

/// `pending-gates <slug> <after> <tags> <chain> <verb>`: the board gate tags, space-separated.
fn op_pending_gates(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let r = writer(c, &w).pending_gates(word(c, 0), word(c, 1), word(c, 2), word(c, 3), word(c, 4));
    match r {
        Ok(g) => {
            print!("{g}");
            Ok(0)
        }
        Err(e) => refuse(&e),
    }
}

/// `add-gates <slug> <after> <tags>`: `<item slugs>\x1f<open rows>\x1f<what holds it>\x1e`.
fn op_add_gates(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    match writer(c, &w).add_gates(word(c, 0), word(c, 1), word(c, 2), notes(c)) {
        Ok([items, rows, hold]) => {
            print!("{items}\x1f{rows}\x1f{hold}\x1e");
            Ok(0)
        }
        Err(e) => refuse(&e),
    }
}

/// `board-gates <slug> <tags> --add-hold H --after-items I --after-rows R`: the gate tags.
fn op_board_gates(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let flag = |k: &str| c.flag(k).unwrap_or("");
    let r = writer(c, &w).board_gates(
        word(c, 0),
        word(c, 1),
        flag("--add-hold"),
        flag("--after-items"),
        flag("--after-rows"),
    );
    match r {
        Ok(g) => {
            print!("{g}");
            Ok(0)
        }
        Err(e) => refuse(&e),
    }
}

/// `check-tags <tags> [--slug S] [--own-pr-set P] [--board-gate]`: refuse a hold tag the queue
/// could not read.
fn op_check_tags(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let slug = c.flag("--slug").filter(|s| !s.is_empty());
    let set = c.flag("--own-pr-set").unwrap_or("");
    match writers::check_tags(
        &w,
        c.word(0, "tags")?,
        slug,
        set,
        c.flag("--board-gate").is_some(),
    ) {
        Ok(()) => Ok(0),
        Err(m) => refuse(&m),
    }
}

/// `check-after <slugs> [--slug S]`: refuse an `after:` that can never release.
fn op_check_after(c: &Call) -> Result<i32, String> {
    let dir = c.need("--dir")?;
    match writers::check_after(
        std::path::Path::new(dir),
        word(c, 0),
        c.flag("--slug").unwrap_or(""),
    ) {
        Ok(()) => Ok(0),
        Err(m) => refuse(&m),
    }
}

/// `start-gate <slug> <after> <tags> <verb> <fix> [<item file>]`.
fn op_start_gate(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    match writer(c, &w).start_gate(
        word(c, 0),
        word(c, 1),
        word(c, 2),
        word(c, 3),
        word(c, 4),
        word(c, 5),
    ) {
        Ok(()) => Ok(0),
        Err(m) => refuse(&m),
    }
}

/// `hold-reason <file>`: why a queued item cannot start yet; nothing when it can.
fn op_hold_reason(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let why = writer(c, &w).hold_reason(c.word(0, "an item file")?);
    if !why.is_empty() {
        println!("{why}");
    }
    Ok(0)
}

/// `gate-row <row> <profile> <lane> <tag>...`: the command on stdout; exit 1 when notes did not take it.
fn op_gate_row(c: &Call) -> Result<i32, String> {
    let gates: Vec<&str> = c.words.iter().skip(3).map(String::as_str).collect();
    let (hint, took) = writers::gate_row(
        notes(c),
        c.word(0, "a row")?,
        word(c, 1),
        word(c, 2),
        &gates,
    );
    println!("{hint}");
    Ok(if took { 0 } else { EX_NO })
}

/// The ops of the gate verb and its writers; none for any other op.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    Some(match c.op.as_str() {
        "gate" => op_gate(c),
        "outbox-filed" => op_outbox_filed(c),
        "pending-gates" => op_pending_gates(c),
        "add-gates" => op_add_gates(c),
        "board-gates" => op_board_gates(c),
        "check-tags" => op_check_tags(c),
        "check-after" => op_check_after(c),
        "start-gate" => op_start_gate(c),
        "hold-reason" => op_hold_reason(c),
        "gate-row" => op_gate_row(c),
        "waits-on" => Ok(i32::from(!writers::waits_on(word(c, 0), word(c, 1)))),
        "waits-turn" => Ok(match writers::waits_turn(word(c, 0), word(c, 1)) {
            Some(m) => {
                println!("{m}");
                0
            }
            None => EX_NO,
        }),
        "dispatch-held" => {
            hold_world(c).map(|w| i32::from(!writer(c, &w).dispatch_held(word(c, 0))))
        }
        _ => return None,
    })
}
