//! `notes outbox`'s line verbs, as in every list store (`.local/src/docs/stores.md`): one line of
//! `## Outbox` shown, edited, dropped to `## Dropped`, restored, and `## Dropped` listed.

use super::{closing, lines, lock, read, record_put, HEADING};
use crate::config::Profile;
use crate::ingest::{self, Event};
use crate::project_tasks::Pick;
use crate::{line_store, md, project_tasks, sheet};
use agent_core::cli::Logger;
use anyhow::Result;

/// `notes outbox show <query>`: the line `query` names, its words and then its detail lines.
pub fn show_line(p: &Profile, pick: &Pick) -> Result<i32> {
    let lines = lines(p)?;
    let Some(line) = line_store::picked(pick, &lines)? else {
        return line_store::no_match("outbox line", pick);
    };
    line_store::print_line(line);
    Ok(0)
}

/// `notes outbox edit <query> --to <words>`: the line's words replaced; its bullet, checkbox,
/// marker and detail lines stay. Recorded as a page edit records a reworded line: the old words
/// close and the new open, so `notes log --steps` follows it.
pub fn edit_line(p: &Profile, log: &Logger, pick: &Pick, to: &str) -> Result<i32> {
    let to = line_store::new_words(to, "outbox")?;
    let _lock = lock(p)?;
    let content = read(p)?;
    let n = project_tasks::picked_line(pick, &sheet::lines_in(&content, HEADING))?;
    let Some((out, was)) =
        n.and_then(|n| line_store::edit(&content, HEADING, |l| l.line == n, &to))
    else {
        return line_store::no_match("outbox line", pick);
    };
    md::write_atomic(&p.outbox, &out)?;
    record_put(p, &content, &out);
    project_tasks::inbox_changed(p);
    log.info("outbox", "edited a line");
    println!("edited {} -> {to}", was.text);
    Ok(0)
}

/// `notes outbox drop <query> --why <reason>`: the line moved to the outbox's `## Dropped`,
/// stamped with the reason, the day and who dropped it, and recorded as `dropped` with that why.
/// The person's own answer to "which project is this about?" and the triager's skip of a
/// session's follow-up (`#from/`) are the callers: a human's line nobody asked about is never
/// dropped. `outbox restore` puts it back.
pub fn drop_line(p: &Profile, log: &Logger, pick: &Pick, why: &str) -> Result<i32> {
    let why = line_store::reason(why)?;
    let _lock = lock(p)?;
    let content = read(p)?;
    let n = project_tasks::picked_line(pick, &sheet::lines_in(&content, HEADING))?;
    let by = agent_core::caller::stamp();
    let stamp = line_store::stamp_today(&why, &by);
    let Some((out, line)) =
        n.and_then(|n| line_store::drop(&content, HEADING, |l| l.line == n, &stamp))
    else {
        return line_store::no_match("outbox line", pick);
    };
    md::write_atomic(&p.outbox, &out)?;
    let ev = closing("dropped", "", &line, Some(&why));
    ingest::record(p, &ev);
    log.info("outbox", "dropped a line");
    println!("dropped {}", ev.text);
    Ok(0)
}

/// `notes outbox restore <query>`: the `## Dropped` entry `query` names back at its place in
/// `## Outbox`, recorded as `restored`, and the sweep woken to route it.
pub fn restore_line(p: &Profile, log: &Logger, pick: &Pick) -> Result<i32> {
    let _lock = lock(p)?;
    let content = read(p)?;
    let Some((out, gone)) =
        line_store::restore(&content, HEADING, |d| line_store::dropped_hits(pick, d))
    else {
        eprintln!("no dropped outbox line matches '{pick}'");
        return Ok(1);
    };
    md::write_atomic(&p.outbox, &out)?;
    project_tasks::inbox_changed(p);
    let mut ev = Event::new(
        "restored",
        "outbox",
        "",
        &md::without_project_tag(&gone.text),
    );
    ev.key = Some(agent_core::lines::fold_line(&gone.text));
    ingest::record(p, &ev);
    log.info("outbox", "restored a line");
    println!("restored {}", gone.text);
    Ok(0)
}

/// `notes outbox dropped [--json]`: the outbox's `## Dropped`, as `ptask <p> inbox dropped`
/// prints a sheet's.
pub fn dropped(p: &Profile, json: bool) -> Result<i32> {
    line_store::print_dropped(&line_store::dropped(&read(p)?), json);
    Ok(0)
}
