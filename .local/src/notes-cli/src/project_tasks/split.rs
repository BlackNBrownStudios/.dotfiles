//! `ptask split`: one open board row replaced by the rows it is, in one write (ar-7823)

use super::*;

/// A row of a split, as `--as` typed it: the row line, then its own detail lines (the brief).
struct Child {
    text: String,
    details: Vec<String>,
}

/// The arguments of `ptask split`.
#[derive(clap::Args)]
pub struct SplitArgs {
    /// The open row to split (its id). None splits the lists waiting in `## Inbox`
    #[arg(value_name = "ID", requires = "rows")]
    pub(super) id: Option<String>,
    /// A typed row to put in its place: `type(area): title` with its tags; later lines of the
    /// value are its own detail lines (its brief). Repeatable
    #[arg(
        long = "as",
        value_name = "ROW",
        requires = "id",
        allow_hyphen_values = true
    )]
    pub(super) rows: Vec<String>,
    /// A detail line under every row, after its own. Repeatable
    #[arg(long, value_name = "LINE", requires = "id", allow_hyphen_values = true)]
    pub(super) detail: Vec<String>,
}

/// `notes ptask <name> split`: with no id the inbox lists ([`inbox_split`]), with one the row.
pub fn split(p: &Profile, log: &Logger, name: &str, a: &SplitArgs, lane: Lane) -> Result<i32> {
    match &a.id {
        None => inbox_split(p, name),
        Some(id) => split_row(p, log, name, id, &a.rows, &a.detail, lane),
    }
}

/// `notes ptask <name> [--owner <who>] split <id> --as "<row>" [--as ...] [--detail <line>]...`: the open
/// row `id` closed `dropped: split -> <ids>` and the `--as` rows written in its place, in one write
/// of the sheet, so the work is never on the board twice or not at all. One `--as` is a rewrite in
/// place under a new id. Each `--as` value is a typed row line, and any later lines of the value
/// are that row's own detail lines (its brief); `details` go under every row after them. Each row
/// gets the parent's `#of/` when it names none, and `#from/<id>`; the CLI takes no id without a
/// `--as`.
///
/// Before anything is written each row must pass what any row on the board passes
/// ([`checked_block`]). A split replaces work already on the board, so it is no new want: the
/// per-project pause passes it by the admission row `notes-continue`, and with that row off it
/// holds it as any new row. Refused before any write: a row with no id, an epic, and a row
/// with open children (file or drop them first). A started row is split too, so its shaping item
/// can split the row it owns. A row gated `#after/<id>` waits on the new rows instead
/// ([`free_waiters`]).
pub fn split_row(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    rows: &[String],
    details: &[String],
    lane: Lane,
) -> Result<i32> {
    let id = id.trim().to_lowercase();
    if !md::is_row_id(&id) {
        bail!("split takes the id of an open row (like ar-142), not '{id}'");
    }
    let Some((path, content)) = sheet_and_content(p, name)? else {
        eprintln!("'{name}' has no {} sheet", lane.name());
        return Ok(1);
    };
    let Some((n, parent)) = open_row(&content, &id) else {
        eprintln!("no open row {id} on {name}'s {} lane", lane.name());
        return Ok(1);
    };
    let dir = projects::project_dir(p, name)?;
    refuse_parent(p, name, &dir, &id, &parent)?;
    let lines: Vec<&str> = content.lines().collect();
    let mut children = rows
        .iter()
        .map(|r| child_of(r, &parent, &id, details))
        .collect::<Result<Vec<_>>>()?;
    phase_lines(&mut children, plan_phase(&md::brief_details(&lines, n - 1)));
    let block = match checked_block(p, name, &dir, (&content, n), &children, lane)? {
        Ok(block) => block,
        Err(code) => return Ok(code),
    };
    let ids: Vec<String> = block.iter().filter_map(|l| md::row_id(l)).collect();
    let why = format!("split -> {}", ids.join(", "));
    let stamp = crate::board::id_rows::drop_stamp(p, Some(&why), None)?;
    let closed_parent = md::add_marker(&closed(&parent), &stamp);
    let new = md::insert_under_heading(
        &with_line(&content, n, &closed_parent),
        sheet::TASKS,
        &block,
    );
    write_sheet(&path, &new)?;
    note_ids(&dir, &block)?;
    warn_long(open_rows(&block));

    let mut ev = crate::ingest::Event::row("split", name, name, lane.name(), &parent);
    ev.why = Some(why.clone());
    crate::ingest::record(p, &ev);
    log.info("ptask", &format!("{id} on {name}: {why}"));
    free_waiters(p, log, name, &id, &ids);
    println!("{id}: {why}");
    for l in &block {
        println!("  {l}");
    }
    Ok(0)
}

/// The open row `id` of `content`: its line number (1-based) and its line.
fn open_row(content: &str, id: &str) -> Option<(usize, String)> {
    let pick = Pick::Id(id.to_string());
    sheet::open_rows(content)
        .into_iter()
        .find(|(_, l)| pick.hits(l))
        .map(|(n, l)| (n, l.to_string()))
}

/// Refuse to split `parent` (id `id`, in the project at `dir`): an epic is split by filing rows
/// under it, and a row with open children, in this project or another, would leave them under a
/// closed row.
fn refuse_parent(p: &Profile, name: &str, dir: &Path, id: &str, parent: &str) -> Result<()> {
    if crate::epics::is_epic(parent) {
        bail!("{id} is an epic: an epic is split by filing rows under it, so nothing was split");
    }
    let mut open = crate::epics::Index::of(dir, projects::open_version(dir)).open_under(id);
    open.extend(open_elsewhere(p, name, &HashSet::from([id.to_string()]))?);
    if !open.is_empty() {
        bail!(
            "{id} has {} open child row(s) ({}): file or drop them first, so nothing was split",
            open.len(),
            open.join(", ")
        );
    }
    Ok(())
}

/// The stamped block of `children` for `name`'s sheet (`content`, its parent on line `n`), once
/// each row passes what any row on the board passes: no epic on the agent board, no two rows the
/// same, no twin of an open row other than the parent (exit 3), the grammar, the ready check
/// ([`unready_block`]: typed, a brief, sized S or M, no `#plan`), an id for every row, and the
/// pause ([`crate::gate::pause_refusal`], exit 6), which passes them while
/// `notes-continue` is on. `Err` is the exit code of a refusal already printed.
fn checked_block(
    p: &Profile,
    name: &str,
    dir: &Path,
    (content, n): (&str, usize),
    children: &[Child],
    lane: Lane,
) -> Result<std::result::Result<Vec<String>, i32>> {
    let texts: Vec<&str> = children.iter().map(|c| c.text.as_str()).collect();
    refuse_epic_on_board(lane, &texts)?;
    let mut keys: Vec<String> = texts.iter().map(|t| md::task_key(t)).collect();
    keys.sort();
    if let Some(w) = keys.windows(2).find(|w| w[0] == w[1]) {
        bail!(
            "two --as rows are the same row ({}), so nothing was split",
            w[0]
        );
    }
    // Without the parent, so a rewrite in place is no twin of the row it replaces.
    let others = with_line(content, n, "");
    if let Some((t, twin)) = texts
        .iter()
        .find_map(|t| twin_id(&others, t, None).map(|w| (t, w)))
    {
        eprintln!("'{t}' twins open row {twin}: drop the row with --dup {twin}, or split it into rows that are new, so nothing was split");
        return Ok(Err(3));
    }
    // On one sheet a child is done by whoever does its parent.
    let parent = content.lines().nth(n.saturating_sub(1)).unwrap_or("");
    let owner = crate::agent_sheet::owner(parent);
    let block =
        crate::agent_sheet::stamp_owner(child_block(p, name, dir, content, children)?, owner);
    if let Some(why) = projects::row_findings(&block.join("\n"), lane == Lane::Agent).first() {
        bail!("{why}, so nothing was split");
    }
    if let Some((row, why)) = unready_block(lane, &block) {
        bail!(
            "not ready for the agent board: {} ({why}), so nothing was split",
            md::task_text(&row)
        );
    }
    if let Some(row) = block
        .iter()
        .find(|l| md::is_open_task(l) && md::row_id(l).is_none())
    {
        bail!("{name} has no tracker code to id its rows (project-map.json), so the parent could not name them: {row}, and nothing was split");
    }
    // A split's rows are work already on the board: they pass the pause while `notes-continue` is on.
    if lane == Lane::Agent && !crate::admission::exempt(crate::admission::CONTINUE) {
        let canon = dir.file_name().map_or(name.into(), |n| n.to_string_lossy());
        for row in block.iter().filter(|l| md::is_open_task(l)) {
            if let Some(why) = crate::gate::pause_refusal(p, &canon, row, None) {
                eprintln!("{why}");
                return Ok(Err(crate::gate::EXIT_GATED));
            }
        }
    }
    Ok(Ok(block))
}

/// `content` with its line `n` (1-based) replaced by `line`, every line ending kept.
fn with_line(content: &str, n: usize, line: &str) -> String {
    content
        .split_inclusive('\n')
        .enumerate()
        .map(|(i, raw)| {
            if i + 1 == n {
                format!("{line}{}", &raw[raw.trim_end_matches(['\n', '\r']).len()..])
            } else {
                raw.to_string()
            }
        })
        .collect()
}

/// The row `typed` stands for under `parent` (id `id`): its first line the row, `#agent`, any
/// carried origin and any typed `#from/` off, the parent's `#of/` when it names none and
/// `#from/<id>` on, so a child names one row it came from; its later lines and then `shared` its
/// detail lines.
fn child_of(typed: &str, parent: &str, id: &str, shared: &[String]) -> Result<Child> {
    let (line, more) = typed.trim().split_once('\n').unwrap_or((typed.trim(), ""));
    let mut text = without_tags(
        &without_carried_tags(&md::without_agent_tag(line.trim())),
        "from/",
    );
    if !projects::is_typed(&text) {
        bail!(
            "'{text}' is not `type(area): title` (notes-cli docs/board.md, \"The task row\"), so nothing was split"
        );
    }
    if crate::epics::parent_of(&text).is_none() {
        if let Some(epic) = crate::epics::parent_of(parent) {
            text = format!("{text} #of/{epic}");
        }
    }
    text = format!("{text} #from/{id}");
    let mut details = Vec::new();
    if !more.trim().is_empty() {
        details.push(md::dedent(more));
    }
    details.extend(shared.iter().cloned());
    Ok(Child { text, details })
}

/// A plan phase a brief names: the phase head as written (`Phase 9`, `Phases 6 and 7`) and the
/// plan's path as written (a leading `~` kept).
struct PlanPhase {
    head: String,
    plan: String,
}

/// The first line of `details` (each may hold several) that opens "Phase 9 of the plan <plan>"
/// or "Phases 6 and 7 of the plan <plan>", the line `agent-queue add --plan` writes on a phase's
/// row. The path ends at the first ".md" followed by the line's end or one of `.,;:) `. The parse
/// matches the fleet crate's `owners::task_plan_phases`, which agent-land reads a closed row's phase by.
fn plan_phase(details: &[String]) -> Option<PlanPhase> {
    details.iter().flat_map(|d| d.lines()).find_map(|l| {
        let (head, rest) = l.split_once(" of the plan ")?;
        let nums = head
            .strip_prefix("Phases ")
            .or_else(|| head.strip_prefix("Phase "))?;
        if !nums
            .split(" and ")
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let end = rest.match_indices(".md").map(|(i, _)| i + 3).find(|&i| {
            rest[i..]
                .chars()
                .next()
                .is_none_or(|c| ".,;:) ".contains(c))
        })?;
        Some(PlanPhase {
            head: head.to_string(),
            plan: rest[..end].to_string(),
        })
    })
}

/// The last `(P<N>)` in a row's text: the phase number add --plan titles a phase's row with.
fn title_phase(text: &str) -> Option<u32> {
    text.match_indices("(P")
        .filter_map(|(i, _)| {
            let digits = &text[i + 2..];
            let n = digits.bytes().take_while(u8::is_ascii_digit).count();
            if n > 0 && digits[n..].starts_with(')') {
                digits[..n].parse().ok()
            } else {
                None
            }
        })
        .last()
}

/// Gives each child of a split of a plan phase row its own phase line (`phase_line`); a parent
/// with no phase line gives none.
fn phase_lines(children: &mut [Child], phase: Option<PlanPhase>) {
    let Some(ph) = phase else { return };
    let alone = children.len() == 1;
    let nums: Vec<Option<u32>> = children.iter().map(|c| title_phase(&c.text)).collect();
    for (c, n) in children.iter_mut().zip(&nums) {
        let twin = n.is_some() && nums.iter().filter(|m| *m == n).count() > 1;
        phase_line(c, &ph, alone, twin);
    }
}

/// The canonical "Phase N of the plan <plan>" line first in `c`'s brief, when the parent's brief
/// names a plan phase (`ph`) and `c`'s own names none: N is the `(P<N>)` of `c`'s title, else, when
/// `c` is the one row of a rewrite in place (`alone`), the parent's phase head. A child of a
/// split into several rows with no `(P<N>)` gets none, since the parent's phase is not its alone,
/// and so does each child whose `(P<N>)` another child shares (`twin`): the first to close would
/// tick the phase with the other still open.
/// Why: split wrote only the session's "as phase 88 of <plan> says", which no reader parses, so
/// the plan box stayed open when the row closed (2026-12-17, ar-10392).
fn phase_line(c: &mut Child, ph: &PlanPhase, alone: bool, twin: bool) {
    if plan_phase(&c.details).is_some() {
        return;
    }
    let head = match title_phase(&c.text) {
        Some(n) if twin => {
            eprintln!(
                "'{}' shares (P{n}) with another row of the split, so it carries no line of {}'s phases",
                c.text, ph.plan
            );
            return;
        }
        Some(n) => format!("Phase {n}"),
        None if alone => ph.head.clone(),
        None => {
            eprintln!(
                "'{}' names no (P<N>), so it carries no line of {}'s phases",
                c.text, ph.plan
            );
            return;
        }
    };
    c.details
        .insert(0, format!("{head} of the plan {}", ph.plan));
}

/// The stamped rows of `children` for `name`'s sheet (`content`, in `dir`), each followed by its
/// own detail lines, with consecutive ids from [`new_rows`].
fn child_block(
    p: &Profile,
    name: &str,
    dir: &Path,
    content: &str,
    children: &[Child],
) -> Result<Vec<String>> {
    let texts: Vec<String> = children.iter().map(|c| c.text.clone()).collect();
    let cur = version_in(dir, content);
    let rows = new_rows(
        p,
        name,
        dir,
        &NewRows {
            texts: &texts,
            cur,
            ..Default::default()
        },
    )?;
    let mut block = Vec::new();
    for (row, child) in rows.into_iter().zip(children) {
        block.push(row);
        block.extend(md::brief_lines("", &child.details));
    }
    Ok(block)
}
