//! `notes outbox`: one cross-org file (`<vault>/outbox.md`, its `## Outbox`) where the human
//! and agents drop work for any project. The inbox sweep (`agentctl-inbox-triage`) picks each
//! line's project and runs `notes outbox move`, which puts the line in that project's
//! `## Inbox`. The sweep then files it from there in the same pass. Each move goes in the ingest
//! record (`ingest.rs`), which the inbox status page shows.
//!
//! The section has the inbox grammar (`sheet::lines_in`), so a line is any top-level line and
//! its indented lines are its details. A `#p:<name>` word names the project: when it matches one
//! exactly the sweep moves the line with no model, and when it matches none (a typo, a shortened
//! name) `notes outbox move` exits 3 and the sweep hands the line to the model with the word as a hint.
//!
//! A pasted list is split first (`sheet::split_lists`, run by `notes outbox split` at the start of
//! each sweep): a line with two or more checkboxes directly under it becomes one line per item, so
//! each ask routes alone, and its heading's words, `#p:`, `#agent`, `#plan`, `#go` and priority go on each.
//!
//! A look word marks a question (`md::look_tag`): `#ask` for a quick answer, `#investigate` for a
//! longer look. The sweep answers it with one read-only model call and `notes outbox answer`
//! takes the line out of the outbox and writes the question and answer to today's
//! `captures/<date>.md`, so it never reaches a project's inbox or becomes a row.
//!
//! Every tag a line may carry is one row of `md::INTAKE_TAGS`, which the skeleton's header,
//! `notes outbox tags` and `show --json` (agent-web's legend) print.
//!
//! The section is also a doc the human edits from agent-web's Daily outbox view: `notes outbox show`
//! gives its path, its items and their hash, and `notes outbox put --base <hash>` replaces them only when
//! nothing wrote the file since (compare-and-swap), so a page never clobbers a sweep's move.
//! Every write here holds one lock (`.outbox.lock` beside the file); `move_line`, which writes a
//! ptask sheet too, takes the ptask lock before it, the order every ptask verb takes them in.

use crate::config::Profile;
use crate::ingest::{self, Event};
use crate::project_tasks::Pick;
use crate::{line_store, md, project_tasks, projects, sheet};
use agent_core::cli::Logger;
use anyhow::{bail, Result};
use std::fs;

pub(crate) const HEADING: &str = "Outbox";

/// `move_line`'s exit when the project name matches no current project.
pub(crate) const EXIT_NO_PROJECT: i32 = 3;

fn skeleton() -> String {
    let rows: String = md::INTAKE_TAGS
        .iter()
        .map(|(tag, does)| format!("| `{tag}` | {does} |\n"))
        .collect();
    format!(
        "# Outbox\n\nOne item per line, for any project. The inbox sweep routes each to its project's inbox and files it there; what went where is on the inbox status page. A tag can go anywhere on the line, first included; `#ask` and `#investigate` lead it or end it.\n\n| Tag | Does |\n|---|---|\n{rows}\n## {HEADING}\n"
    )
}

/// `md::INTAKE_TAGS` as JSON, `[{tag, does}]`.
fn tags_json() -> serde_json::Value {
    md::INTAKE_TAGS
        .iter()
        .map(|(tag, does)| serde_json::json!({"tag": tag, "does": does}))
        .collect()
}

/// `notes outbox tags [--json]`: the intake tag table, `tag<TAB>does` per line, or `[{tag, does}]`.
pub fn tags(json: bool) -> Result<i32> {
    if json {
        println!("{}", tags_json());
    } else {
        for (tag, does) in md::INTAKE_TAGS {
            println!("{tag}\t{does}");
        }
    }
    Ok(0)
}

pub(crate) fn read(p: &Profile) -> Result<String> {
    match fs::read_to_string(&p.outbox) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(skeleton()),
        Err(e) => Err(e.into()),
    }
}

/// Write the skeleton when the outbox does not exist yet, so a file opened from the daily note's
/// link already has its `## Outbox` and a line typed under it is seen by the sweep.
pub(crate) fn ensure(p: &Profile) -> Result<()> {
    if p.outbox.exists() {
        return Ok(());
    }
    if let Some(dir) = p.outbox.parent() {
        fs::create_dir_all(dir)?;
    }
    md::write_atomic(&p.outbox, &skeleton())?;
    Ok(())
}

/// The outbox's write lock, released when dropped. `add`, `move` and `put` each read, change and
/// write the whole file, so without it a page's `put` could land between a sweep's read and
/// write and one of the two writes would be lost.
fn lock(p: &Profile) -> Result<md::FileLock> {
    let dir = p
        .outbox
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    md::lock_file(&dir.join(".outbox.lock"))
}

/// The `## Outbox` body as the editor shows it: every line under the heading, blank lines at
/// either end dropped, trailing spaces trimmed.
fn items(content: &str) -> Vec<String> {
    let lines: Vec<&str> = content.lines().collect();
    let Some(span) = md::section_span(&lines, HEADING) else {
        return Vec::new();
    };
    let mut out: Vec<String> = lines[span]
        .iter()
        .map(|l| l.trim_end().to_string())
        .collect();
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let lead = out.iter().take_while(|l| l.is_empty()).count();
    out.drain(..lead);
    out
}

/// The items' compare-and-swap base (`md::fnv1a`).
fn hash(items: &[String]) -> String {
    md::fnv1a(&items.join("\n"))
}

fn show_json(p: &Profile, content: &str) -> serde_json::Value {
    let items = items(content);
    serde_json::json!({
        "path": p.outbox,
        "hash": hash(&items),
        "text": items.join("\n"),
        "waiting": crate::waiting::outbox_in(content).len(),
        "tags": tags_json(),
    })
}

/// `notes outbox show [--json]`: the items as text, or `{path, hash, text, waiting, tags}`, `hash`
/// the value `put --base` takes and `tags` the intake tag table.
pub fn show(p: &Profile, json: bool) -> Result<i32> {
    let content = read(p)?;
    if json {
        println!("{}", show_json(p, &content));
    } else {
        for l in items(&content) {
            println!("{l}");
        }
    }
    Ok(0)
}

/// What a compare-and-swap put did (`notes outbox put`, `notes put`): wrote, or found the file
/// changed since `base` (nothing written).
#[derive(Debug, PartialEq)]
pub(crate) enum Put {
    Written(serde_json::Value),
    Stale(serde_json::Value),
}

pub(crate) fn put_items(p: &Profile, base: &str, text: &str) -> Result<Put> {
    let _lock = lock(p)?;
    let content = read(p)?;
    if hash(&items(&content)) != base {
        return Ok(Put::Stale(show_json(p, &content)));
    }
    let mut new: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).collect();
    while new.last().is_some_and(|l| l.is_empty()) {
        new.pop();
    }
    let lead = new.iter().take_while(|l| l.is_empty()).count();
    new.drain(..lead);
    let lines: Vec<&str> = content.lines().collect();
    let out = match md::section_span(&lines, HEADING) {
        Some(span) => {
            let mut out: Vec<String> = lines[..span.start].iter().map(|l| l.to_string()).collect();
            out.extend(new.iter().cloned());
            if span.end < lines.len() {
                out.push(String::new());
                out.extend(lines[span.end..].iter().map(|l| l.to_string()));
            }
            let mut s = out.join("\n");
            s.push('\n');
            s
        }
        None => sheet::put_in(&content, HEADING, &new),
    };
    if out != content {
        md::write_atomic(&p.outbox, &out)?;
        project_tasks::inbox_changed(p);
        record_put(p, &content, &out);
    }
    Ok(Put::Written(show_json(p, &out)))
}

/// The lines of `from` that `against` lacks, counted: a line `against` holds once and `from` twice
/// is one surplus.
fn surplus<'a>(
    from: &'a [sheet::InboxLine],
    against: &[sheet::InboxLine],
) -> Vec<&'a sheet::InboxLine> {
    let mut left: Vec<&str> = against.iter().map(|l| l.raw.as_str()).collect();
    from.iter()
        .filter(|l| match left.iter().position(|r| *r == l.raw) {
            Some(i) => {
                left.swap_remove(i);
                false
            }
            None => true,
        })
        .collect()
}

/// The record of a `put`, which rewrites the whole outbox from the page. A line the page took
/// out closes as `dropped`, keyed by the words of the line it closes, and a line it put in opens
/// as `added`, so a line the page reworded is one of each: the old words close and the new open.
/// Written with no event, the old line would stay open in `notes log --steps` for good.
fn record_put(p: &Profile, old: &str, new: &str) {
    let (was, now) = (sheet::lines_in(old, HEADING), sheet::lines_in(new, HEADING));
    let (gone, came) = (surplus(&was, &now), surplus(&now, &was));
    // A line only reformatted (spacing, tag order) keeps its words, so it stays the one open line.
    let reworded = |l: &sheet::InboxLine, others: &[&sheet::InboxLine]| {
        let key = agent_core::lines::fold_line(&l.text);
        !others
            .iter()
            .any(|o| agent_core::lines::fold_line(&o.text) == key)
    };
    for l in gone.iter().filter(|l| reworded(l, &came)) {
        ingest::record(p, &closing("dropped", "", l, Some(PUT_WHY)));
    }
    for l in came.iter().filter(|l| reworded(l, &gone)) {
        ingest::record(p, &Event::row("added", "outbox", "", "", &l.raw));
    }
}

/// The `why` of a `dropped` a page edit records: no triage verdict, so the keyed dedupe
/// (`project_tasks::proposed_earlier`) does not count it as a proposal triage turned away.
pub(crate) const PUT_WHY: &str = "edited out of the outbox";

/// The `why` of the `moved` a line left waiting in its project's Inbox records.
pub(crate) const INBOXED_WHY: &str = "not ready for its board: it waits in its project's Inbox";

/// Whether `e` is a verdict that turned a proposal away, whichever project it was for: triage's
/// `dropped` of a line (not a page edit's, [`PUT_WHY`], and not the close of a board row: that
/// row was filed, so its done, dup or drop turned nothing away and a key that trips again is a
/// new proposal, ar-8910), or the `moved` of a line left waiting in its project's Inbox
/// ([`INBOXED_WHY`]). The keyed dedupe (`project_tasks::proposed_earlier`) reads these, and the
/// intake ledger keeps them ([`crate::intake_ledger::note`]) so it reads another host's too
/// (ar-8529).
pub(crate) fn turns_away(e: &ingest::Event) -> bool {
    match e.action.as_str() {
        "dropped" => e.why.as_deref() != Some(PUT_WHY) && !e.is_row_write(),
        "moved" => e.from == "outbox" && e.why.as_deref() == Some(INBOXED_WHY),
        _ => false,
    }
}

/// [`turns_away`] for a proposal for project `name`: a `dropped` counts only from the outbox or
/// `name`'s own Inbox (`from == name`; the close of one of its board rows is no [`turns_away`]).
pub(crate) fn turned_away(e: &ingest::Event, name: &str) -> bool {
    turns_away(e) && (e.action != "dropped" || e.from == name || e.from == "outbox")
}

/// `ev`, an intake event that takes the outbox line `line` out of the outbox, joined to that line:
/// its [`Event::key`] is the line's own words folded, the key the line was opened with, whatever
/// words `ev` shows for it.
fn closes(mut ev: Event, line: &sheet::InboxLine) -> Event {
    ev.key = Some(agent_core::lines::fold_line(&line.text));
    ev
}

/// The event that takes the outbox line `line` out of the outbox as `action`.
fn closing(action: &str, to: &str, line: &sheet::InboxLine, why: Option<&str>) -> Event {
    let mut ev = Event::new(action, "outbox", to, &md::without_project_tag(&line.text));
    ev.why = ingest::set(why);
    closes(ev, line)
}

/// `notes outbox put --base <hash>`: replace the outbox's items with stdin. Exit 3, with the
/// current `show --json` printed and nothing written, when the file changed since `base`.
pub fn put(p: &Profile, log: &Logger, base: &str, text: &str) -> Result<i32> {
    match put_items(p, base, text)? {
        Put::Written(v) => {
            log.info("outbox", &format!("put {}", p.outbox.display()));
            println!("{v}");
            Ok(0)
        }
        Put::Stale(v) => {
            println!("{v}");
            eprintln!("the outbox changed since {base}; nothing written");
            Ok(3)
        }
    }
}

/// The lines waiting in the outbox, oldest first.
pub(crate) fn lines(p: &Profile) -> Result<Vec<sheet::InboxLine>> {
    Ok(sheet::lines_in(&read(p)?, HEADING))
}

/// Turn the lists waiting in the outbox into one line per ask (`sheet::split_lists`), the first
/// step of a triage sweep. Does not touch the inbox flag: the sweep that runs this reads after it.
pub fn split(p: &Profile) -> Result<i32> {
    let _lock = lock(p)?;
    let content = read(p)?;
    let (out, lists) = sheet::split_lists(&content, HEADING);
    if out != content {
        md::write_atomic(&p.outbox, &out)?;
    }
    ingest::record_splits(p, "outbox", &lists);
    Ok(0)
}

/// `notes outbox add <text>`: append `- [ ] <text>` to the outbox and wake the sweep.
pub fn add(p: &Profile, log: &Logger, text: &str) -> Result<i32> {
    let text = text.trim();
    if text.is_empty() {
        bail!("nothing to add (provide the item's text)");
    }
    crate::project_tasks::refuse_carried_origin(text)?;
    crate::project_tasks::refuse_carried_cause(text)?;
    crate::at_gate::refuse_unread("", text)?;
    let line = format!("- [ ] {text}");
    append(p, log, std::slice::from_ref(&line))?;
    println!("outbox: {line}");
    Ok(0)
}

/// What [`append`] did with a block.
#[derive(Debug, PartialEq)]
pub(crate) enum Appended {
    /// Written as a new line.
    Written,
    /// Nothing written: the line already waits there, byte for byte, or the twin it would join
    /// already names its writer.
    Waiting,
    /// A session's follow-up that repeats a waiting one: its writer went on that line, which now
    /// reads as this.
    Joined(String),
}

/// Append `block`, a top-level line and its indented details, to the outbox and wake the sweep,
/// unless that line already waits there, and record it in the ingest log. A session's follow-up
/// that twins a waiting one ([`waiting_twin`]) joins it instead: its `#from/<writer>` goes on that
/// line, its details that line lacks go under it, and the record says `joined`. Every writer of the outbox
/// goes through here, so each line is swept and recorded the same way.
pub(crate) fn append(p: &Profile, log: &Logger, block: &[String]) -> Result<Appended> {
    let Some(line) = block.first() else {
        return Ok(Appended::Waiting);
    };
    let _lock = lock(p)?;
    let content = read(p)?;
    let waiting = sheet::lines_in(&content, HEADING);
    if waiting.iter().any(|l| &l.raw == line) {
        return Ok(Appended::Waiting);
    }
    // A line keyed by a cause already waiting under that cause is the same fault again.
    let cause = project_tasks::Cause::of(line);
    if cause.is_some()
        && waiting
            .iter()
            .any(|l| project_tasks::Cause::of(&l.raw) == cause)
    {
        return Ok(Appended::Waiting);
    }
    if let Some((twin, joined)) = waiting_twin(&waiting, line) {
        let Some(out) = joined_content(&content, twin, &joined, &block[1..]) else {
            return Ok(Appended::Waiting);
        };
        md::write_atomic(&p.outbox, &out)?;
        let mut ev = Event::row("joined", "outbox", "", "", line);
        ev.why = Some(format!("repeats the waiting line: {}", twin.text));
        ingest::record(p, &ev);
        log.info("outbox", "joined a repeat to its waiting twin");
        return Ok(Appended::Joined(joined));
    }
    if let Some(dir) = p.outbox.parent() {
        fs::create_dir_all(dir)?;
    }
    md::write_atomic(&p.outbox, &sheet::put_in(&content, HEADING, block))?;
    project_tasks::inbox_changed(p);
    ingest::record(p, &Event::row("added", "outbox", "", "", line));
    log.info("outbox", &format!("added to {}", p.outbox.display()));
    Ok(Appended::Written)
}

/// The waiting session line that `line`, a session's follow-up, repeats, and that line with
/// `line`'s `#from/<writer>` added (and its `#want/<channel>` when the twin has none): a session
/// line of the same project and lane whose row is `line`'s twin by intake's own check
/// ([`project_tasks::twins`]). A sibling, a line from the same `#from/` item in other words, is no
/// twin, as on the board. None for any other line, the human's own words among them.
fn waiting_twin<'a>(
    waiting: &'a [sheet::InboxLine],
    line: &str,
) -> Option<(&'a sheet::InboxLine, String)> {
    let new = sheet::InboxLine {
        line: 0,
        raw: line.to_string(),
        text: sheet::inbox_text(line),
        details: Vec::new(),
        last: 0,
    };
    let row = self::waiting(&new)?;
    let from = row.from.as_deref()?;
    let cause = project_tasks::Cause::of(line);
    // Each candidate as a sheet row, its outbox index as the row id, and one `was:` detail per
    // writer it names, since `sibling` reads one `#from/` item a line: a joined line has several.
    let mut rows = format!("## {}\n", sheet::TASKS);
    for (i, l) in waiting.iter().enumerate() {
        let Some(w) = self::waiting(l)
            .filter(|w| w.from.is_some() && w.project == row.project && w.lane == row.lane)
        else {
            continue;
        };
        // A line keyed by another cause is another fault, however alike its words.
        if project_tasks::Cause::of(&l.raw).is_some_and(|c| Some(&c) != cause.as_ref()) {
            continue;
        }
        rows.push_str(&format!("- [ ] {} <!-- id:ob-{i} -->\n", w.text));
        for f in md::find_hashtags_cased(&l.text)
            .iter()
            .filter_map(|t| t.strip_prefix("from/"))
        {
            rows.push_str(&format!("  was: #from/{f} {}\n", w.text));
        }
    }
    let at: usize = project_tasks::twins(&rows, &row.text, Some(&new.text))
        .find_map(md::row_id)?
        .strip_prefix("ob-")?
        .parse()
        .ok()?;
    let twin = waiting.get(at)?;
    let mut joined = md::add_tag(&twin.raw, &format!("#from/{from}"));
    let has_want = md::find_hashtags(&twin.raw)
        .iter()
        .any(|t| t.starts_with("want/"));
    if let Some(want) = row.want.as_deref().filter(|_| !has_want) {
        joined = md::add_tag(&joined, &format!("#want/{want}"));
    }
    Some((twin, joined))
}

/// `content` with the waiting line `twin` reading `joined` and each of `details` it lacks under
/// it, or None when that changes nothing.
fn joined_content(
    content: &str,
    twin: &sheet::InboxLine,
    joined: &str,
    details: &[String],
) -> Option<String> {
    let more: Vec<&str> = details
        .iter()
        .map(String::as_str)
        .filter(|d| !d.trim().is_empty() && !twin.details.iter().any(|t| t == d.trim()))
        .collect();
    if joined == twin.raw && more.is_empty() {
        return None;
    }
    let mut lines: Vec<&str> = content.lines().collect();
    lines.splice(twin.last..twin.last, more);
    lines[twin.line - 1] = joined;
    Some(format!("{}\n", lines.join("\n")))
}

/// `notes outbox list [--json]`: TSV `line<TAB>text`, or one JSON array of
/// `{line, raw, text, details, project, look, question}`, `project` the `#p:` name when the line
/// forces one, `look` the look it is marked for (`"ask"` or `"investigate"`, else null) and
/// `question` a look line's text without its tags (null on any other line).
pub fn list(p: &Profile, json: bool) -> Result<i32> {
    let lines = lines(p)?;
    if json {
        let rows: Vec<serde_json::Value> = lines
            .iter()
            .map(|l| {
                let look = md::look_tag(&l.raw);
                serde_json::json!({
                    "line": l.line, "raw": l.raw, "text": l.text, "details": l.details,
                    "project": md::project_tag(&l.raw),
                    "look": look.map(md::Look::word),
                    "question": look.map(|_| question(&l.text)),
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    for l in &lines {
        println!("{}\t{}", l.line, l.text);
    }
    Ok(0)
}

/// `notes outbox move --project <p> -- <raw>`: take the outbox line that is `raw` byte for byte
/// and put it, its `#p:` word taken off, at the end of `<p>`'s `## Inbox`. The inbox is written
/// first, so a failed second write leaves the line in both places (seen twice, and
/// `inbox_put` does not write it twice) and never in neither. A name that is no project leaves
/// the line where it is and exits 3 (`EXIT_NO_PROJECT`), so a caller can tell it from a failure.
pub fn move_line(
    p: &Profile,
    log: &Logger,
    project: &str,
    why: Option<&str>,
    raw: &str,
) -> Result<i32> {
    // The project sheet is a ptask sheet, so its write holds the ptask lock too, taken before the
    // outbox's as every ptask verb takes them (`ptask --owner agent add` appends here under its ptask
    // lock). Taken the other way round, a triage move and an agent add deadlock.
    let _sheet = p.lock(project_tasks::LOCK)?;
    let _lock = lock(p)?;
    let content = read(p)?;
    let Some((rest, line)) = sheet::take_in(&content, HEADING, |l| l.raw == raw) else {
        eprintln!("no outbox line is '{raw}'");
        return Ok(1);
    };
    let dir = match projects::project_dir(p, project) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}; the line stays in the outbox");
            return Ok(EXIT_NO_PROJECT);
        }
    };
    let mut block = vec![md::without_project_tag(&line.raw)];
    block.extend(md::detail_lines("", &line.details));
    let sheet = project_tasks::inbox_put(p, &dir, project, &block)?;
    md::write_atomic(&p.outbox, &rest)?;
    let text = md::without_project_tag(&line.text);
    ingest::record(
        p,
        &Event {
            why: ingest::set(why),
            ..Event::new("moved", "outbox", project, &text)
        },
    );
    log.info("outbox", &format!("moved to {}", sheet.display()));
    // The last line is the line as the inbox now holds it (its `#p:` word is gone), which the
    // sweep needs to file it from there.
    println!("moved {text}\n  -> {project} inbox\n  line: {}", block[0]);
    Ok(0)
}

/// A look line's question: its text without its look and routing tags (`#p:`, `#high`, ...),
/// which file nothing on a line that is answered.
fn question(text: &str) -> String {
    md::without_look_and_routing_tags(text)
}

/// `notes outbox answer -- <raw>`, the answer on stdin: take the outbox line that is `raw` byte
/// for byte out of the outbox and write it, with the answer, to today's `captures/<date>.md` as
/// `- HH:MM <look>: <question> - <answer's first line>` (`ask` or `investigate`, the line's tag;
/// a line with neither is an `ask`), the answer's other lines indented under it.
/// The capture is written first, so a failed second write leaves the question in both places
/// (answered twice, never lost). The line is not moved to a project and files no row.
pub fn answer(p: &Profile, log: &Logger, raw: &str, answer: &str) -> Result<i32> {
    let answer = answer.trim();
    if answer.is_empty() {
        bail!("nothing to answer with (give the answer on stdin)");
    }
    let _lock = lock(p)?;
    let content = read(p)?;
    let Some((rest, line)) = sheet::take_in(&content, HEADING, |l| l.raw == raw) else {
        eprintln!("no outbox line is '{raw}'");
        return Ok(1);
    };
    let look = md::look_tag(&line.raw).unwrap_or(md::Look::Ask);
    let question = question(&line.text);
    let mut rows = answer.lines();
    let mut body = format!(
        "{}: {question} - {}",
        look.word(),
        rows.next().unwrap_or_default().trim()
    );
    for r in rows {
        // A continuation that begins `- ` would read as a capture of its own.
        let r = r.trim();
        let r = r
            .strip_prefix("- ")
            .map_or(r.to_string(), |t| format!("* {t}"));
        body.push_str(&format!("\n  {r}"));
    }
    let file = crate::inbox::append(p, &body)?;
    md::write_atomic(&p.outbox, &rest)?;
    // Shown as the question it asked, joined to the line it answers.
    let ev = Event::new("answered", "outbox", "inbox", &question);
    ingest::record(p, &closes(ev, &line));
    log.info("outbox", &format!("answered in {}", file.display()));
    println!("answered {question}\n  -> {}", file.display());
    Ok(0)
}

/// `notes outbox show <query>`: the line `query` names, its words and then its detail lines.
pub fn show_line(p: &Profile, pick: &Pick) -> Result<i32> {
    let lines = lines(p)?;
    let Some(n) = project_tasks::picked_line(pick, &lines)? else {
        return no_line(pick);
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

/// `notes outbox edit <query> --to <words>`: the line's words replaced; its bullet, checkbox,
/// marker and detail lines stay. Recorded as a page edit records a reworded line: the old words
/// close and the new open, so `notes log --steps` follows it.
pub fn edit_line(p: &Profile, log: &Logger, pick: &Pick, to: &str) -> Result<i32> {
    let to = agent_core::lines::one_line(to);
    if to.trim().is_empty() {
        bail!("--to needs words; `outbox drop` takes a line out");
    }
    let _lock = lock(p)?;
    let content = read(p)?;
    let n = project_tasks::picked_line(pick, &sheet::lines_in(&content, HEADING))?;
    let Some((out, was)) =
        n.and_then(|n| line_store::edit(&content, HEADING, |l| l.line == n, to.trim()))
    else {
        return no_line(pick);
    };
    md::write_atomic(&p.outbox, &out)?;
    record_put(p, &content, &out);
    project_tasks::inbox_changed(p);
    log.info("outbox", "edited a line");
    println!("edited {} -> {}", was.text, to.trim());
    Ok(0)
}

/// `notes outbox drop <query> --why <reason>`: the line moved to the outbox's `## Dropped`,
/// stamped with the reason, the day and who dropped it, and recorded as `dropped` with that why.
/// The person's own answer to "which project is this about?" and the triager's skip of a
/// session's follow-up (`#from/`) are the callers: a human's line nobody asked about is never
/// dropped. `outbox restore` puts it back.
pub fn drop_line(p: &Profile, log: &Logger, pick: &Pick, why: &str) -> Result<i32> {
    let why = agent_core::lines::one_line(why);
    if why.trim().is_empty() {
        bail!("--why needs a reason (vague, dup, done, stale, not-work, split, or your own words)");
    }
    let _lock = lock(p)?;
    let content = read(p)?;
    let n = project_tasks::picked_line(pick, &sheet::lines_in(&content, HEADING))?;
    let by = line_store::who();
    let stamp = line_store::Stamp {
        why: why.trim(),
        on: chrono::Local::now().date_naive(),
        by: &by,
    };
    let Some((out, line)) =
        n.and_then(|n| line_store::drop(&content, HEADING, |l| l.line == n, &stamp))
    else {
        return no_line(pick);
    };
    md::write_atomic(&p.outbox, &out)?;
    let ev = closing("dropped", "", &line, Some(why.trim()));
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

/// What a line verb prints and exits with when its query names no outbox line.
fn no_line(pick: &Pick) -> Result<i32> {
    eprintln!("no outbox line matches '{pick}'");
    Ok(1)
}

/// `idea_line`'s exit when the line is no note to self: an agent's (`#agent` or `#from/`), or
/// one that asks for a look (`#ask`, `#investigate`) or a plan (`#plan`, `#go`).
pub(crate) const EXIT_NOT_IDEA: i32 = 2; // mechanism: an exit code callers branch on, no operator choice

/// `notes outbox idea --project <p> -- <raw>`: take the person's own outbox line that is `raw`
/// byte for byte and append it, its `#p:` word off, to `<p>`'s `ideas.md` as `- [ ] <text>`
/// (the template header first when the file is new): a note to self that names no task waits
/// there, not in Needs you (triage's `idea` verdict). `ideas.md` is the person's own file
/// (`improve` never writes it), so a line an agent wrote stays and exits 2 ([`EXIT_NOT_IDEA`]),
/// as does a look or a plan line, whose ask would be lost there; a name that is no project exits
/// 3. The idea is written first, so a failed second write leaves it in both places, never in
/// neither, and a block already in the file is not written twice.
pub fn idea_line(p: &Profile, log: &Logger, project: &str, raw: &str) -> Result<i32> {
    let _lock = lock(p)?;
    let content = read(p)?;
    let Some((rest, line)) = sheet::take_in(&content, HEADING, |l| l.raw == raw) else {
        eprintln!("no outbox line is '{raw}'");
        return Ok(1);
    };
    let from = md::find_hashtags_cased(&line.text)
        .iter()
        .any(|t| t.starts_with("from/"));
    if from || md::agent_tag(&line.text) {
        eprintln!(
            "'{raw}' is an agent's line; ideas.md takes only the person's own words, so it stays"
        );
        return Ok(EXIT_NOT_IDEA);
    }
    let plan = line
        .text
        .split_whitespace()
        .any(|w| w.eq_ignore_ascii_case("#plan") || w.eq_ignore_ascii_case("#go"));
    if plan || md::look_tag(&line.raw).is_some() {
        eprintln!("'{raw}' asks for a look or a plan, which ideas.md would lose, so it stays");
        return Ok(EXIT_NOT_IDEA);
    }
    let dir = match projects::project_dir(p, project) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}; the line stays in the outbox");
            return Ok(EXIT_NO_PROJECT);
        }
    };
    let text = md::without_project_tag(&line.text);
    let mut block = vec![format!("- [ ] {text}")];
    block.extend(md::detail_lines("  ", &line.details));
    let name = project_map::canonical(project);
    let file = append_idea(&dir, &name, &block)?;
    md::write_atomic(&p.outbox, &rest)?;
    let why = format!("moved: {name} ideas.md");
    ingest::record(p, &closing("dropped", "", &line, Some(&why)));
    log.info("outbox", &format!("idea to {}", file.display()));
    println!("moved {text}\n  -> {}", file.display());
    Ok(0)
}

/// Add `block` to `dir/ideas.md`, the template header first when the file is new: at the end, or
/// above the person's `## Doc notes` heading, whose bullets an agent folds into repo docs (README
/// "Project files"). Nothing when the whole block is already there, so a retried move writes once.
fn append_idea(dir: &std::path::Path, name: &str, block: &[String]) -> Result<std::path::PathBuf> {
    let path = dir.join("ideas.md");
    // Only a missing file is empty: an unreadable one must not get a second header.
    let mut body = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => bail!("reading {}: {e}", path.display()),
    };
    if body.is_empty() {
        body = format!("{}\n\n", projects::ideas_template(name).trim_end());
    } else if !body.ends_with('\n') {
        body.push('\n');
    }
    let add: String = block.iter().map(|l| format!("{l}\n")).collect();
    if format!("\n{body}").contains(&format!("\n{add}")) {
        return Ok(path);
    }
    let mut off = 0;
    let doc_notes = body.split_inclusive('\n').find_map(|l| {
        let here = off;
        off += l.len();
        (l.trim_end() == "## Doc notes").then_some(here)
    });
    match doc_notes {
        Some(at) => body.insert_str(at, &format!("{add}\n")),
        None => body.push_str(&add),
    }
    md::write_atomic(&path, &body)?;
    Ok(path)
}

/// Take the outbox line that is `raw` byte for byte out of the outbox and record it as `action`
/// (`dropped`, or `moved` to `to` for a line that went on waiting in a project's Inbox).
fn take_line(
    p: &Profile,
    log: &Logger,
    raw: &str,
    action: &str,
    to: &str,
    why: Option<&str>,
) -> Result<i32> {
    let _lock = lock(p)?;
    let content = read(p)?;
    let Some((rest, line)) = sheet::take_in(&content, HEADING, |l| l.raw == raw) else {
        eprintln!("no outbox line is '{raw}'");
        return Ok(1);
    };
    md::write_atomic(&p.outbox, &rest)?;
    let ev = closing(action, to, &line, why);
    ingest::record(p, &ev);
    log.info("outbox", &format!("{action} a line"));
    println!("{action} {}", ev.text);
    Ok(0)
}

/// An automated line `notes outbox file` files: the project it names, the lane (`#agent` is the
/// agent board), its row text with the routing tags off, its `#want/` channel and carried origin.
struct Waiting {
    project: String,
    lane: crate::agent_sheet::Lane,
    text: String,
    want: Option<String>,
    origin: Option<&'static str>,
    from: Option<String>,
}

/// The routing tags an automated line carries that are no part of its row: `#from/<writer>`,
/// `#want/<channel>`, `#origin/<name>` (`project_tasks::inbox_followup` wrote them).
const ROUTING: [&str; 3] = ["from/", "want/", "origin/"];

/// `l` as an automated line: one that names its project (`#p:`) and its writer (`#from/`) or the
/// agent board (`#agent`), is no question (`#ask`, `#investigate`), and whose text is a typed row.
/// None for any other line, the human's own words among them: those stay for the person.
fn waiting(l: &sheet::InboxLine) -> Option<Waiting> {
    let project = md::project_tag(&l.raw)?;
    let tags = md::find_hashtags_cased(&l.text);
    let tag = |prefix: &str| {
        tags.iter()
            .find_map(|t| t.strip_prefix(prefix).map(str::to_string))
    };
    let agent = md::agent_tag(&l.text);
    if md::look_tag(&l.raw).is_some() || (tag("from/").is_none() && !agent) {
        return None;
    }
    let words = md::before_marker(&l.text);
    let mut text = md::without_agent_tag(&md::without_project_tag(words));
    for t in tags
        .iter()
        .filter(|t| ROUTING.iter().any(|r| t.starts_with(r)))
    {
        text = md::drop_tag(&text, &format!("#{t}"));
    }
    let text = text.trim().to_string();
    projects::is_typed(&text).then(|| Waiting {
        project: project_map::canonical(&project),
        lane: if agent {
            crate::agent_sheet::Lane::Agent
        } else {
            crate::agent_sheet::Lane::Human
        },
        want: tag("want/"),
        from: tag("from/"),
        origin: project_tasks::carried_origin(&l.text),
        text,
    })
}

/// `notes outbox file [--dry-run]`: while inbox-triage is off (`stages::triage_off`), file each
/// automated line waiting in the outbox on its board through `ptask add`'s own path
/// (`project_tasks::intake::file`, gated and paused as `Writer::self_files` says), and drop the line once
/// its row is on the board or joined an open twin. A line the gate or a paused board refuses (exit
/// 6), or the add refuses, stays, its reason on stderr; the human's own words always stay. While
/// triage is on the outbox is its own, so this refuses. A dry run prints each line it would file.
pub fn file_waiting(p: &Profile, log: &Logger, dry: bool) -> Result<i32> {
    if !crate::stages::triage_off() {
        bail!("inbox-triage is on, so the outbox is its to file: `notes outbox file` runs only while `agentctl enabled inbox-triage` exits 1");
    }
    file_lines(p, log, dry, Some(project_tasks::QUEUE_BIN))
}

/// [`file_waiting`] once triage reads off, `queue` the agent-queue its rows ask for overlapping
/// live work (`project_tasks::overlap`): a test calls it directly, with none.
pub(crate) fn file_lines(p: &Profile, log: &Logger, dry: bool, queue: Option<&str>) -> Result<i32> {
    // Lines counted by their `Fate`, and lines left.
    let (mut n, mut left) = ([0; 3], 0);
    for l in lines(p)? {
        let Some(w) = waiting(&l) else {
            continue;
        };
        if dry {
            println!("file\t{}\t{}\t{}", w.project, w.lane.name(), w.text);
            n[Fate::Filed as usize] += 1;
            continue;
        }
        // The ptask lock first, then the outbox's (take_line), the order every ptask verb takes them in.
        let _sheet = p.lock(project_tasks::LOCK)?;
        let writer = project_tasks::Writer::outbox_line(w.origin, w.from.as_deref())
            .asking(queue)
            // The cause its marker carries (`ptask add --cause`), stamped on the row it files.
            .with_cause(project_tasks::Cause::of(&l.raw));
        let rc = project_tasks::intake::file(
            p,
            log,
            &w.project,
            &w.text,
            &l.details,
            None,
            w.want.as_deref(),
            w.lane,
            &writer,
            Some(crate::standing::SYSTEMS_BIN),
        );
        match rc
            .map_err(|e| e.to_string())
            .and_then(|rc| outcome(rc, writer.inboxes()).ok_or_else(|| format!("exit {rc}")))
        {
            Ok((fate, why)) => {
                // A line not ready for its board still waits, now in its project's Inbox: it
                // moved there, and its filing closes it. Dropped, its later filing matches no line.
                match fate {
                    Fate::Inboxed => take_line(p, log, &l.raw, "moved", &w.project, Some(why))?,
                    _ => take_line(p, log, &l.raw, "dropped", "", Some(why))?,
                };
                n[fate as usize] += 1;
            }
            Err(e) => {
                eprintln!("left ({e}): {}", l.raw);
                left += 1;
            }
        }
    }
    let [filed, joined, inboxed] = n;
    if dry {
        println!("outbox file: {filed} line(s) to file");
    } else {
        println!("outbox file: filed {filed}, joined {joined} to an open twin, {inboxed} not ready to its Inbox, left {left}");
    }
    Ok(0)
}

/// Where an outbox line filed while inbox-triage is off went; its index counts it.
#[derive(Clone, Copy)]
enum Fate {
    Filed,
    Joined,
    Inboxed,
}

/// What `intake::file`'s exit `rc` for an outbox line means while inbox-triage is off: its fate
/// and the why its line leaves the outbox with, or None when the line stays. A row the board's
/// ready check turned away (ready.rs) waits in its project's Inbox, unless its writer inboxes,
/// which put it back in the outbox instead.
fn outcome(rc: i32, inboxes: bool) -> Option<(Fate, &'static str)> {
    match rc {
        0 => Some((Fate::Filed, "filed on its board: inbox-triage is off")),
        3 => Some((Fate::Joined, "joined its open twin: inbox-triage is off")),
        project_tasks::EXIT_INBOXED if !inboxes => Some((Fate::Inboxed, INBOXED_WHY)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vault with one project, `demo`, and its human sheet.
    fn vault(tag: &str) -> (std::path::PathBuf, Profile, Logger) {
        let root = std::env::temp_dir().join(format!("outbox-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut p = crate::config::test_profile(&root.to_string_lossy());
        let projects = root.join("lab/projects/current");
        let dir = projects.join("demo");
        fs::create_dir_all(&dir).unwrap();
        let index = root.join("lab/projects/index.md");
        fs::write(
            &index,
            "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
        )
        .unwrap();
        fs::write(dir.join("summary.md"), "# demo\n").unwrap();
        fs::write(dir.join("README.md"), "# demo\n\n## Tasks\n- [ ] row\n").unwrap();
        p.projects = Some(projects);
        p.project_index = Some(index);
        let log = Logger::new(root.join(".state/log"), false);
        (root, p, log)
    }

    #[test]
    fn add_makes_the_file_once_and_wakes_the_sweep() {
        let (root, p, log) = vault("add");
        add(&p, &log, "the gun shot is late").unwrap();
        add(&p, &log, "the gun shot is late").unwrap();
        add(&p, &log, "loading screen options #p:demo").unwrap();
        let got = lines(&p).unwrap();
        let texts: Vec<&str> = got.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            ["the gun shot is late", "loading screen options #p:demo"]
        );
        assert!(fs::read_to_string(&p.outbox)
            .unwrap()
            .starts_with("# Outbox\n"));
        assert!(
            project_tasks::inbox_flag(&p).exists(),
            "an add must wake the sweep"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Two sessions file the same fault: one line waits, naming both. Negative control: with
    /// `append`'s `waiting_twin` branch taken out, the second write adds a second line.
    #[test]
    fn a_repeat_from_another_session_joins_the_waiting_line() {
        let (root, p, log) = vault("twin");
        let fault = "fix(ci): forgejo apk add times out on the runner";
        let by = |w: &str, rest: &str| vec![format!("- [ ] #agent #p:demo #from/{w} {rest}")];
        let a = by("sess-a", fault);
        assert_eq!(append(&p, &log, &a).unwrap(), Appended::Written);
        let joined = format!("{} #from/sess-b #want/discord", a[0]);
        let mut b = by("sess-b", &format!("#want/discord {fault}"));
        b.push("  apk fetch: I/O error".into());
        assert_eq!(
            append(&p, &log, &b).unwrap(),
            Appended::Joined(joined.clone())
        );
        // The same session again, and the twin already names it: nothing written.
        assert_eq!(append(&p, &log, &b).unwrap(), Appended::Waiting);
        let raws =
            |p: &Profile| -> Vec<String> { lines(p).unwrap().into_iter().map(|l| l.raw).collect() };
        assert_eq!(raws(&p), std::slice::from_ref(&joined));
        assert_eq!(lines(&p).unwrap()[0].details, ["apk fetch: I/O error"]);
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        assert!(
            rec.lines()
                .any(|e| e.contains(r#""action":"joined""#) && e.contains("sess-b")),
            "a join is recorded:\n{rec}"
        );

        // Each of these stays its own line: a sibling (other words from a writer the line names,
        // the first or a joined one), the human's own words, another project, the other lane.
        let rest = [
            by("sess-a", &format!("{fault} image")),
            by("sess-b", &format!("{fault} again")),
            vec![format!("- [ ] #agent #p:demo {fault}")],
            vec![format!("- [ ] #agent #p:other #from/sess-c {fault}")],
            vec![format!("- [ ] #p:demo #from/sess-c {fault}")],
        ];
        for block in &rest {
            assert_eq!(
                append(&p, &log, block).unwrap(),
                Appended::Written,
                "{}",
                block[0]
            );
        }
        let mut want = vec![joined];
        want.extend(rest.iter().map(|b| b[0].clone()));
        assert_eq!(raws(&p), want);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_makes_a_file_a_typed_line_is_read_from_and_keeps_an_existing_one() {
        let (root, p, _log) = vault("ensure");
        ensure(&p).unwrap();
        let mut s = fs::read_to_string(&p.outbox).unwrap();
        s.push_str("- typed by hand\n");
        fs::write(&p.outbox, &s).unwrap();
        ensure(&p).unwrap();
        let got = lines(&p).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "typed by hand");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_answer_takes_the_question_out_and_writes_both_to_todays_inbox() {
        let (root, p, log) = vault("answer");
        fs::write(
            &p.outbox,
            format!(
                "{}- [ ] #ask is my mac ok? #p:demo\n- [ ] stays\n",
                skeleton()
            ),
        )
        .unwrap();
        use md::Look::{Ask, Investigate};
        assert_eq!(md::look_tag("- [ ] #ask is my mac ok? #p:demo"), Some(Ask));
        assert_eq!(md::look_tag("- [ ] is the nas up? #ask #p:demo"), Some(Ask));
        assert_eq!(
            md::look_tag("- [ ] document the #ask flow in the README"),
            None
        );
        // Tags first: routing words before or after the look tag do not hide it.
        assert_eq!(
            md::look_tag("- [ ] #p:demo #high #ask is the nas up?"),
            Some(Ask)
        );
        assert_eq!(
            md::look_tag("#Investigate why the nas is slow #p:demo"),
            Some(Investigate)
        );
        assert_eq!(
            md::look_tag("why is it slow #investigate #high"),
            Some(Investigate)
        );
        assert_eq!(
            md::look_tag("- [ ] #p:demo #agent write the #investigate docs"),
            None
        );
        assert_eq!(
            answer(
                &p,
                &log,
                "- [ ] #ask is my mac ok? #p:demo",
                "Yes, up 3 days.\n- load 0.2\n"
            )
            .unwrap(),
            0
        );
        let left: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.text).collect();
        assert_eq!(left, ["stays"]);
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let note = fs::read_to_string(p.captures.join(format!("{day}.md"))).unwrap();
        assert!(
            note.contains("ask: is my mac ok? - Yes, up 3 days.\n  * load 0.2\n"),
            "{note}"
        );
        let sheet = fs::read_to_string(root.join("lab/projects/current/demo/README.md")).unwrap();
        assert!(!sheet.contains("mac"), "an ask files nothing: {sheet}");
        let ev = ingest::on_day(&p, &day);
        assert_eq!(
            (
                ev[0].action.as_str(),
                ev[0].from.as_str(),
                ev[0].text.as_str()
            ),
            ("answered", "outbox", "is my mac ok?")
        );
        // A line that is no longer there is refused and nothing is written.
        assert_eq!(answer(&p, &log, "- [ ] gone", "x").unwrap(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_investigate_answer_is_captured_under_its_own_word() {
        let (root, p, log) = vault("investigate");
        let raw = "- [ ] #p:demo #high #investigate why is the nas slow";
        fs::write(&p.outbox, format!("{}{raw}\n", skeleton())).unwrap();
        assert_eq!(answer(&p, &log, raw, "Disk 3 is resyncing.").unwrap(), 0);
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let note = fs::read_to_string(p.captures.join(format!("{day}.md"))).unwrap();
        assert!(
            note.contains("investigate: why is the nas slow - Disk 3 is resyncing."),
            "{note}"
        );
        assert!(lines(&p).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_intake_tag_is_in_the_header_and_the_json_from_the_one_table() {
        let s = skeleton();
        let json = tags_json();
        assert_eq!(json.as_array().unwrap().len(), md::INTAKE_TAGS.len());
        for (tag, does) in md::INTAKE_TAGS {
            assert!(s.contains(&format!("| `{tag}` | {does} |")), "{s}");
        }
        // The table's words are the ones the parsers read: each look, each priority, and every
        // other `#` row a routing word.
        for look in md::Look::ALL {
            let word = format!("#{}", look.word());
            assert!(md::INTAKE_TAGS.iter().any(|(t, _)| *t == word), "{word}");
        }
        for (tag, _) in md::INTAKE_TAGS {
            let w = tag
                .split_whitespace()
                .next()
                .unwrap()
                .replace("<name>", "nas");
            if w.starts_with('#') && !md::Look::ALL.iter().any(|l| w == format!("#{}", l.word())) {
                assert!(md::is_routing_word(&w), "{tag}");
            }
        }
        for (_, tag, _) in md::PRIORITIES {
            assert!(
                md::INTAKE_TAGS
                    .iter()
                    .any(|(t, _)| t.split_whitespace().any(|w| w == tag)),
                "{tag}"
            );
        }
        // The header sits above the section, so none of its rows is an item.
        assert!(sheet::lines_in(&s, HEADING).is_empty());
    }

    #[test]
    fn a_move_puts_the_line_in_the_inbox_without_its_tag_and_records_it() {
        let (root, p, log) = vault("move");
        fs::write(
            &p.outbox,
            format!(
                "{}- [ ] loading screen options #p:demo\n  three kinds\n- [ ] stays\n",
                skeleton()
            ),
        )
        .unwrap();
        assert_eq!(
            move_line(
                &p,
                &log,
                "demo",
                Some("#p: tag"),
                "- [ ] loading screen options #p:demo"
            )
            .unwrap(),
            0
        );
        let sheet = fs::read_to_string(root.join("lab/projects/current/demo/README.md")).unwrap();
        assert!(
            sheet.contains("## Inbox\n- [ ] loading screen options\n  three kinds\n"),
            "{sheet}"
        );
        let left: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.text).collect();
        assert_eq!(left, ["stays"]);
        let ev = ingest::on_day(&p, &chrono::Local::now().format("%Y-%m-%d").to_string());
        assert_eq!(
            (
                ev[0].action.as_str(),
                ev[0].from.as_str(),
                ev[0].to.as_str(),
                ev[0].text.as_str()
            ),
            ("moved", "outbox", "demo", "loading screen options")
        );
        assert_eq!(ev[0].why.as_deref(), Some("#p: tag"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unknown_project_leaves_the_line_in_the_outbox() {
        let (root, p, log) = vault("unknown");
        add(&p, &log, "a thing").unwrap();
        let before = fs::read_to_string(&p.outbox).unwrap();
        assert_eq!(
            move_line(&p, &log, "no-such-project", None, "- [ ] a thing").unwrap(),
            EXIT_NO_PROJECT
        );
        assert_eq!(fs::read_to_string(&p.outbox).unwrap(), before);
        assert_eq!(move_line(&p, &log, "demo", None, "- [ ] other").unwrap(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    fn base(p: &Profile) -> String {
        show_json(p, &read(p).unwrap())["hash"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn put_on_the_base_it_read_replaces_the_items_and_keeps_the_header() {
        let (root, p, log) = vault("put");
        add(&p, &log, "one").unwrap();
        add(&p, &log, "two").unwrap();
        let flag = crate::project_tasks::inbox_flag(&p);
        let _ = fs::remove_file(&flag);
        let got = put_items(&p, &base(&p), "- [ ] one\nthree, typed in the page\n\n").unwrap();
        let Put::Written(v) = got else {
            panic!("stale: {got:?}")
        };
        let content = fs::read_to_string(&p.outbox).unwrap();
        assert!(
            content.starts_with("# Outbox\n\nOne item per line"),
            "{content}"
        );
        assert!(
            content.ends_with("## Outbox\n- [ ] one\nthree, typed in the page\n"),
            "{content}"
        );
        let raws: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.raw).collect();
        assert_eq!(raws, ["- [ ] one", "three, typed in the page"]);
        assert_eq!(v["text"], "- [ ] one\nthree, typed in the page");
        assert_eq!(
            v["hash"],
            base(&p).as_str(),
            "the answer names the file as written"
        );
        assert!(flag.exists(), "a put wakes the sweep");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn put_on_a_stale_base_writes_nothing_and_returns_the_file_as_it_is() {
        let (root, p, log) = vault("stale");
        add(&p, &log, "one").unwrap();
        let read_by_page = base(&p);
        // The sweep moves the line while the page is typing.
        assert_eq!(move_line(&p, &log, "demo", None, "- [ ] one").unwrap(), 0);
        let before = fs::read(&p.outbox).unwrap();
        let got = put_items(&p, &read_by_page, "- [ ] one\ntwo").unwrap();
        let Put::Stale(v) = got else {
            panic!("written: {got:?}")
        };
        assert_eq!(fs::read(&p.outbox).unwrap(), before, "byte-identical");
        assert_eq!(v["text"], "");
        assert_eq!(v["waiting"], 0);
        assert_eq!(put(&p, &log, &read_by_page, "x").unwrap(), 3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn put_keeps_a_section_below_the_outbox_and_makes_a_missing_file() {
        let (root, p, _log) = vault("below");
        let empty = hash(&items(&skeleton()));
        let Put::Written(_) = put_items(&p, &empty, "first").unwrap() else {
            panic!()
        };
        assert_eq!(lines(&p).unwrap()[0].raw, "first");
        fs::write(
            &p.outbox,
            "# Outbox\n\n## Outbox\n- a\n\n## Notes\nkeep me\n",
        )
        .unwrap();
        let Put::Written(_) = put_items(&p, &base(&p), "- b").unwrap() else {
            panic!()
        };
        assert_eq!(
            fs::read_to_string(&p.outbox).unwrap(),
            "# Outbox\n\n## Outbox\n- b\n\n## Notes\nkeep me\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn drop_moves_only_the_named_line_to_dropped_and_restore_puts_it_back() {
        let (root, p, log) = vault("drop");
        add(&p, &log, "keep me").unwrap();
        add(&p, &log, "drop me #p:demo").unwrap();
        let raw = Pick::line("- [ ] drop me #p:demo", true).unwrap();
        assert_eq!(drop_line(&p, &log, &raw, "not-work").unwrap(), 0);
        let left: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.text).collect();
        assert_eq!(left, vec!["keep me".to_string()]);
        let gone = line_store::dropped(&read(&p).unwrap());
        assert_eq!(gone.len(), 1);
        assert_eq!(
            (gone[0].text.as_str(), gone[0].why.as_str()),
            ("drop me #p:demo", "not-work")
        );
        // The waiting count and the page's items read `## Outbox` alone, not `## Dropped`.
        assert_eq!(crate::waiting::outbox(&p).len(), 1);
        assert_eq!(items(&read(&p).unwrap()), vec!["- [ ] keep me".to_string()]);
        let rec = fs::read_to_string(ingest::path(&p)).unwrap_or_default();
        assert!(
            rec.contains("\"dropped\"") && rec.contains("not-work"),
            "{rec}"
        );
        // A line that is not there drops nothing (negative control), and a blank why is refused.
        assert_eq!(drop_line(&p, &log, &raw, "not-work").unwrap(), 1);
        assert!(drop_line(&p, &log, &Pick::line("keep", false).unwrap(), " ").is_err());
        assert_eq!(lines(&p).unwrap().len(), 1);
        // The page's whole-section save keeps `## Dropped` below it.
        let base = hash(&items(&read(&p).unwrap()));
        put_items(&p, &base, "- [ ] keep me\n- [ ] new one").unwrap();
        assert_eq!(line_store::dropped(&read(&p).unwrap()).len(), 1);
        // Restore puts it back in `## Outbox` and records it.
        let words = Pick::line("drop me", false).unwrap();
        assert_eq!(restore_line(&p, &log, &words).unwrap(), 0);
        let back: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.raw).collect();
        assert!(
            back.contains(&"- [ ] drop me #p:demo".to_string()),
            "{back:?}"
        );
        assert!(line_store::dropped(&read(&p).unwrap()).is_empty());
        let rec = fs::read_to_string(ingest::path(&p)).unwrap_or_default();
        assert!(rec.contains("\"restored\""), "{rec}");
        assert_eq!(restore_line(&p, &log, &words).unwrap(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    /// An edit rewords one line in place and records it as a page edit records a reworded line:
    /// the old words close and the new open.
    #[test]
    fn edit_rewords_the_named_line_and_records_the_swap() {
        let (root, p, log) = vault("edit");
        add(&p, &log, "keep me").unwrap();
        add(&p, &log, "fix the thing #p:demo").unwrap();
        let pick = Pick::line("fix the", false).unwrap();
        assert_eq!(
            edit_line(&p, &log, &pick, "fix the other thing #p:demo").unwrap(),
            0
        );
        let now: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.raw).collect();
        assert_eq!(
            now,
            vec![
                "- [ ] keep me".to_string(),
                "- [ ] fix the other thing #p:demo".to_string()
            ]
        );
        let rec = fs::read_to_string(ingest::path(&p)).unwrap_or_default();
        assert!(
            rec.contains(PUT_WHY) && rec.contains("fix the other thing"),
            "{rec}"
        );
        // No words is no edit, and a query that names nothing changes nothing.
        assert!(edit_line(&p, &log, &pick, "  ").is_err());
        assert_eq!(
            edit_line(&p, &log, &Pick::line("nothing here", false).unwrap(), "x").unwrap(),
            1
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The page's put rewrites the whole outbox, so what it takes out and puts in is recorded:
    /// each closer carries the key of the line it closes. Negative control: with `record_put`
    /// off, the reworded line would stay open in the replay for good and the new one never open.
    #[test]
    fn a_put_closes_the_lines_it_took_out_and_opens_the_ones_it_put_in() {
        let (root, p, log) = vault("put-record");
        add(&p, &log, "keep this").unwrap();
        add(&p, &log, "old words #p:demo").unwrap();
        let Put::Written(_) =
            put_items(&p, &base(&p), "- [ ]  keep this\n- [ ] new words #p:demo").unwrap()
        else {
            panic!()
        };
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let ev = ingest::on_day(&p, &day);
        let after: Vec<(&str, String)> = ev
            .iter()
            .filter(|e| e.why.as_deref() == Some(PUT_WHY) || e.line_key() == "new words")
            .map(|e| (e.action.as_str(), e.line_key()))
            .collect();
        assert_eq!(
            after,
            [
                ("dropped", "old words".to_string()),
                ("added", "new words".to_string())
            ],
            "a line only reformatted writes nothing"
        );
        let dropped = ev.iter().find(|e| e.action == "dropped").unwrap();
        assert_eq!(dropped.key.as_deref(), Some("old words"));
        assert_eq!(dropped.from, "outbox");
        let _ = fs::remove_dir_all(&root);
    }

    /// An answer shows the question it asked but closes the line it answers: its key is that
    /// line's words folded, not the question's.
    #[test]
    fn an_answer_closes_the_line_by_its_own_key() {
        let (root, p, log) = vault("answer-key");
        let raw = "- [ ] #p:demo #high #ask is my mac ok? #from/bd-9";
        fs::write(&p.outbox, format!("{}{raw}\n", skeleton())).unwrap();
        assert_eq!(answer(&p, &log, raw, "Yes.").unwrap(), 0);
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let ev = ingest::on_day(&p, &day);
        let a = ev.iter().find(|e| e.action == "answered").unwrap();
        assert_eq!(a.text, "is my mac ok? #from/bd-9");
        assert_eq!(a.key.as_deref(), Some("is my mac ok"));
        let _ = fs::remove_dir_all(&root);
    }

    /// A line that goes on waiting in a project's Inbox moved there: recording it `dropped` closed
    /// it while it was still open, and its filing then matched no line.
    #[test]
    fn a_line_left_waiting_in_the_inbox_is_recorded_moved_with_its_own_key() {
        let (root, p, log) = vault("inboxed");
        let raw = "- [ ] #agent #p:demo #from/bd-9 fix(x): a thing";
        fs::write(&p.outbox, format!("{}{raw}\n", skeleton())).unwrap();
        assert_eq!(
            take_line(&p, &log, raw, "moved", "demo", Some("why")).unwrap(),
            0
        );
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let ev = ingest::on_day(&p, &day);
        let m = ev.iter().find(|e| e.action == "moved").unwrap();
        assert_eq!((m.from.as_str(), m.to.as_str()), ("outbox", "demo"));
        assert_eq!(m.key.as_deref(), Some("fix x a thing"));
        assert!(lines(&p).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    /// The person's note to self goes to `ideas.md` byte for byte, once, with the template header
    /// on a new file; an agent's line and a name that is no project stay in the outbox.
    /// Negative control: with the agent check taken out, the `#from/` line lands in `ideas.md`.
    #[test]
    fn an_idea_moves_only_the_persons_own_line_to_ideas_md() {
        let (root, p, log) = vault("idea");
        let mine = "- [ ] Wings, pauper to king #c1209 #urgent #p:demo";
        let agents = "- [ ] #p:demo #from/bd-9 feat(x): wings";
        fs::write(&p.outbox, format!("{}{mine}\n{agents}\n", skeleton())).unwrap();
        let ideas = root.join("lab/projects/current/demo/ideas.md");

        assert_eq!(idea_line(&p, &log, "demo", agents).unwrap(), EXIT_NOT_IDEA);
        assert_eq!(idea_line(&p, &log, "nope", mine).unwrap(), EXIT_NO_PROJECT);
        assert!(!ideas.exists(), "a refused move writes nothing");
        assert_eq!(lines(&p).unwrap().len(), 2);

        assert_eq!(idea_line(&p, &log, "demo", mine).unwrap(), 0);
        let got = fs::read_to_string(&ideas).unwrap();
        assert!(got.starts_with("# demo - ideas\n"), "{got}");
        assert!(
            got.ends_with("\n\n- [ ] Wings, pauper to king #c1209 #urgent\n"),
            "{got}"
        );
        let left: Vec<String> = lines(&p).unwrap().into_iter().map(|l| l.raw).collect();
        assert_eq!(left, [agents]);

        // A retried move of the same words writes nothing twice.
        fs::write(&p.outbox, format!("{}{mine}\n", skeleton())).unwrap();
        assert_eq!(idea_line(&p, &log, "demo", mine).unwrap(), 0);
        assert_eq!(fs::read_to_string(&ideas).unwrap(), got);

        // A look or a plan line is an ask, not a note: it stays.
        for ask in [
            "- [ ] #ask does the nas backup still run?",
            "- [ ] wings for the boss #plan",
        ] {
            fs::write(&p.outbox, format!("{}{ask}\n", skeleton())).unwrap();
            assert_eq!(
                idea_line(&p, &log, "demo", ask).unwrap(),
                EXIT_NOT_IDEA,
                "{ask}"
            );
            assert_eq!(lines(&p).unwrap().len(), 1);
        }
        assert_eq!(fs::read_to_string(&ideas).unwrap(), got);

        // Above the person's Doc notes; the same first line with a new detail is a new block.
        fs::write(&ideas, format!("{got}\n## Doc notes\n\n- readme: say X\n")).unwrap();
        let again = "- [ ] Wings, pauper to king #c1209 #urgent";
        fs::write(&p.outbox, format!("{}{again}\n  on OLED too\n", skeleton())).unwrap();
        assert_eq!(idea_line(&p, &log, "demo", again).unwrap(), 0);
        assert_eq!(
            fs::read_to_string(&ideas).unwrap(),
            format!("{got}\n- [ ] Wings, pauper to king #c1209 #urgent\n    on OLED too\n\n## Doc notes\n\n- readme: say X\n")
        );

        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let ev = ingest::on_day(&p, &day);
        let d = ev.iter().find(|e| e.action == "dropped").unwrap();
        assert_eq!(d.why.as_deref(), Some("moved: demo ideas.md"));
        let _ = fs::remove_dir_all(&root);
    }
}
