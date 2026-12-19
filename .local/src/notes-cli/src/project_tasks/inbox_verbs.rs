//! `notes ptask <name> inbox add|show|edit|drop|restore|dropped`: one line of a project's Inbox,
//! kept by [`crate::line_store`].

use super::*;
use crate::line_store::{self, Stamp};

/// `inbox add <words> [--detail <line>]...`: the words as a new line at the end of `## Inbox`.
pub fn inbox_add(
    p: &Profile,
    log: &Logger,
    name: &str,
    words: &str,
    details: &[String],
) -> Result<i32> {
    let words = agent_core::lines::one_line(words);
    if words.trim().is_empty() {
        bail!("an inbox line needs words");
    }
    let mut block = vec![format!("- {}", words.trim())];
    block.extend(details.iter().map(|d| format!("  {}", d.trim())));
    let path = inbox_put(p, &projects::project_dir(p, name)?, name, &block)?;
    log.info("ptask", &format!("added to {name}'s inbox"));
    println!("{}", path.display());
    Ok(0)
}

/// `inbox show <query>`: the line `query` names, its words and then its detail lines.
pub fn inbox_show(p: &Profile, name: &str, pick: &Pick) -> Result<i32> {
    let lines = match sheet_and_content(p, name)? {
        Some((_, content)) => sheet::inbox_lines(&content),
        None => Vec::new(),
    };
    let Some(n) = picked_line(pick, &lines)? else {
        return no_line(name, pick);
    };
    let line = lines
        .iter()
        .find(|l| l.line == n)
        .expect("picked_line names a line of lines");
    println!("{}", line.text);
    for d in &line.details {
        println!("{d}");
    }
    Ok(0)
}

/// `inbox edit <query> --to <words>`: the line's words replaced; its bullet, marker and detail
/// lines stay.
pub fn inbox_edit(p: &Profile, log: &Logger, name: &str, pick: &Pick, to: &str) -> Result<i32> {
    let to = agent_core::lines::one_line(to);
    if to.trim().is_empty() {
        bail!("--to needs words; `inbox drop` takes a line out");
    }
    let (path, content) = sheet_of(p, name)?;
    let n = picked_line(pick, &sheet::inbox_lines(&content))?;
    let Some((out, line)) =
        n.and_then(|n| line_store::edit(&content, sheet::INBOX, |l| l.line == n, to.trim()))
    else {
        return no_line(name, pick);
    };
    write_sheet(&path, &out)?;
    // A refused line waits until its words change, so new words wake the triager.
    inbox_changed(p);
    log.info("ptask", &format!("edited a line of {name}'s inbox"));
    println!("edited {} -> {}", line.text, to.trim());
    Ok(0)
}

/// `inbox drop <query> --why <reason>`: the line moved to `## Dropped`, stamped with the reason,
/// the day and who dropped it, and recorded as a `dropped` event. `inbox restore` puts it back.
pub fn inbox_drop(p: &Profile, log: &Logger, name: &str, pick: &Pick, why: &str) -> Result<i32> {
    let why = agent_core::lines::one_line(why);
    if why.trim().is_empty() {
        bail!("--why needs a reason (vague, dup, done, stale, not-work, split, or your own words)");
    }
    let (path, content) = sheet_of(p, name)?;
    let n = picked_line(pick, &sheet::inbox_lines(&content))?;
    let by = who();
    let stamp = Stamp {
        why: why.trim(),
        on: chrono::Local::now().date_naive(),
        by: &by,
    };
    let Some((out, line)) =
        n.and_then(|n| line_store::drop(&content, sheet::INBOX, |l| l.line == n, &stamp))
    else {
        return no_line(name, pick);
    };
    write_sheet(&path, &out)?;
    let mut ev = crate::ingest::Event::new("dropped", name, "", &line.text);
    ev.why = crate::ingest::set(Some(why.trim()));
    crate::ingest::record(p, &ev);
    log.info("ptask", &format!("dropped from {name}'s inbox"));
    println!("dropped {}", line.text);
    Ok(0)
}

/// `inbox restore <query>`: the `## Dropped` entry `query` names back at its place in the
/// Inbox, recorded as a `restored` event.
pub fn inbox_restore(p: &Profile, log: &Logger, name: &str, pick: &Pick) -> Result<i32> {
    let (path, content) = sheet_of(p, name)?;
    let Some((out, gone)) = line_store::restore(&content, sheet::INBOX, |d| dropped_hits(pick, d))
    else {
        eprintln!("no dropped line matches '{pick}' in {name}");
        return Ok(1);
    };
    write_sheet(&path, &out)?;
    inbox_changed(p);
    crate::ingest::record(
        p,
        &crate::ingest::Event::new("restored", name, "", &gone.text),
    );
    log.info("ptask", &format!("restored to {name}'s inbox"));
    println!("restored {}", gone.text);
    Ok(0)
}

/// `inbox dropped [--json]`: the entries of `## Dropped`, oldest first: TSV
/// `day<TAB>by<TAB>why<TAB>text` (`-` for an undated day), or one JSON array of
/// `{line, text, why, day, by, details}`.
pub fn inbox_dropped(p: &Profile, name: &str, json: bool) -> Result<i32> {
    let gone = match sheet_and_content(p, name)? {
        Some((_, content)) => line_store::dropped(&content),
        None => Vec::new(),
    };
    let day = |d: &line_store::Dropped| d.on.map(|on| on.format("%Y-%m-%d").to_string());
    if json {
        let rows: Vec<serde_json::Value> = gone
            .iter()
            .map(|d| {
                serde_json::json!({
                    "line": d.entry.line, "text": d.text, "why": d.why, "day": day(d),
                    "by": d.by, "details": d.entry.details,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    for d in &gone {
        let on = day(d).unwrap_or_else(|| "-".into());
        println!("{on}\t{}\t{}\t{}", d.by, d.why, d.text);
    }
    Ok(0)
}

/// The sheet a writing verb changes; a project with none has no inbox to change.
fn sheet_of(p: &Profile, name: &str) -> Result<(PathBuf, String)> {
    sheet_and_content(p, name)?.with_context(|| format!("'{name}' has no task sheet, so no inbox"))
}

/// What a verb prints and exits with when its query names no inbox line.
fn no_line(name: &str, pick: &Pick) -> Result<i32> {
    eprintln!("no inbox line matches '{pick}' in {name}");
    Ok(1)
}

/// Whether `pick` names this dropped entry: its words hold the query, or with `--exact` its
/// whole line or its words as they read before the drop are the query.
fn dropped_hits(pick: &Pick, d: &line_store::Dropped) -> bool {
    match pick {
        Pick::Words(q) | Pick::Id(q) => d.text.to_lowercase().contains(q.as_str()),
        Pick::Exact(whole) => d.entry.raw == *whole || d.text == *whole,
    }
}

/// Who a drop is stamped by: `human` at a terminal, else the vouched runner, else `agent`.
fn who() -> String {
    let w = Writer::from_env(None);
    if w.person {
        "human".into()
    } else {
        w.name.unwrap_or_else(|| "agent".into())
    }
}
