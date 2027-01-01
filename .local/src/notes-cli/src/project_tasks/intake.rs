//! The one intake path to a board: [`file`] writes every row a `ptask add` or an outbox line
//! becomes, for every writer. Its `added` event is built only here ([`added_event`] is private to
//! this module), so a row on a board came through it.

use super::*;

/// A row as its writer asks for it, before any check: what [`file`] takes.
#[derive(Clone, Copy)]
pub struct Intake<'a> {
    pub name: &'a str,
    pub text: &'a str,
    pub details: &'a [String],
    /// The release `--to` names, as typed.
    pub to: Option<&'a str>,
    /// The channel a want came in by ([`projects::WANT_CHANNELS`]), as typed.
    pub want: Option<&'a str>,
    pub lane: Lane,
    pub writer: &'a Writer,
}

/// The one intake path: every `ptask add` and every outbox line `notes outbox file` files comes
/// here, whoever writes it, with the systems command named (a test points it at a stub), or None
/// once the row has its link, so the second pass never looks it up again.
///
/// Who writes decides only where the row goes ([`Writer`]): the person or an intake runner files
/// now; any other writer's row, on either lane and an epic too, waits in
/// the outbox as `[#agent] #p:<name> #from/<writer> [#want/<channel>] <text>` and the command
/// exits [`EXIT_INBOXED`] while inbox-triage reads it, and is filed here at once, gated and paused
/// as triage would, while it is off ([`Writer::self_files`]). That switch is the only branch.
/// Twin refusals (exit 3) come first; a self-filing writer's or triage's epic names a system, and
/// a row like one a live queue item holds is reported as `overlaps <slug>`, never refused.
/// One row type never reaches a sheet from those writers: a human-lane `decide(` row is an ask
/// ([`decision`], ar-8192), posted by `ptask add` before the lock and refused here; any other
/// human-lane row passes the human sheet's door ([`human_door`]) first.
pub(crate) fn file(
    p: &Profile,
    log: &Logger,
    asked: &Intake,
    systems: Option<&str>,
) -> Result<i32> {
    let &Intake { name, writer, .. } = asked;
    let typed = asked.text.trim();
    let lane = writer.epic_lane(typed, asked.lane);
    refuse_carried_tags(typed)?;
    refuse_carried_cause(typed)?;
    // First, before a row is routed to the outbox, whose sweep would refuse it after the writer left.
    crate::split_phase::refuse_row_text(typed)?;
    let (text, row_details) = row_line(typed, asked.details)?;
    refuse_off_the_human_sheet(lane, writer, text, &row_details)?;
    let want = asked.want.map(projects::want_channel).transpose()?;
    let proj_dir = projects::project_dir(p, name)?;
    let to = asked.to.map(parse_to).transpose()?;
    let cur = open_version_for(&proj_dir);
    if let Some(v) = to {
        refuse_behind(v, cur)?;
    }
    // Who writes decides first: a row from an inboxing writer, on either lane and an epic too,
    // is a proposal for inbox-triage, and only a direct agent-lane write is refused an epic.
    let inbox = writer.inboxes_row(text, &row_details);
    writer.refuse_direct(inbox, lane, text, (name, &proj_dir), systems)?;
    if lane == Lane::Agent && !projects::is_typed(text) {
        bail!("'{text}' is not `type(area): title` (notes-cli docs/board.md, \"The task row\"); the agent board takes typed rows only, so nothing was added");
    }
    let path = ensure_task_sheet(&proj_dir, name)?;
    let content = fs::read_to_string(&path)?;
    if lane == Lane::Human && !projects::is_typed(text) {
        return inbox_untyped(p, log, &proj_dir, asked, to, want);
    }
    let d = Draft {
        row: Intake {
            text,
            details: &row_details,
            lane,
            ..*asked
        },
        want,
        proj_dir,
        to,
        cur,
        path,
        content,
    };
    if d.refused(p) {
        return Ok(3);
    }
    propose(p, log, &d, systems, inbox)
}

/// The human sheet's one door, before the row is routed to the outbox, whose triage would refuse
/// it after the writer left: a choice is an ask (posted before the lock, so refused here), and any
/// other typed human-lane row passes [`human_door`]. An untyped line waits in the sheet's Inbox,
/// where triage files it through the same door.
fn refuse_off_the_human_sheet(
    lane: Lane,
    writer: &Writer,
    text: &str,
    details: &[String],
) -> Result<()> {
    if decision::routes_to_ask(lane, writer, text) {
        bail!("a choice is an ask, never a row (~/.local/src/docs/capabilities.md): `notes ptask add` posts a human-lane `decide(` row with `agent-ask post` before it takes the ptask lock, and this path holds it, so the row is left, not filed");
    }
    if lane == Lane::Human && projects::is_typed(text) {
        if let Some(why) = human_door(writer, text, details)? {
            bail!("{why}");
        }
    }
    Ok(())
}

/// The row line of `typed` and the details it files with: a stamped row's text is its first line
/// and any later lines go before its details, so the tags and id marker land on the row line, the
/// only line a pick or the board reads.
pub(super) fn row_line<'a>(typed: &'a str, details: &[String]) -> Result<(&'a str, Vec<String>)> {
    let (text, more) = typed.split_once('\n').unwrap_or((typed, ""));
    let text = text.trim_end();
    if text.is_empty() {
        bail!("nothing to add (provide task text)");
    }
    projects::refuse_retired_tag("", text)?;
    let mut row_details = details.to_vec();
    if !more.trim().is_empty() {
        row_details.insert(0, md::dedent(more));
    }
    Ok((text, row_details))
}

/// A row [`file`] has read and found no twin for: what each later step reads.
struct Draft<'a> {
    /// The row as asked, its text cut to the row line, any later lines led into its details, on
    /// the lane its writer may file it.
    row: Intake<'a>,
    want: Option<&'static str>,
    proj_dir: PathBuf,
    to: Option<V>,
    cur: Option<V>,
    path: PathBuf,
    content: String,
}

impl Draft<'_> {
    /// Whether the row is a twin of an open one, refused (exit 3). A caused row twins the open row
    /// with its cause first, whatever either title says, and never a title twin keyed by another
    /// cause ([`other_causes_out`]). A human's want that joins an
    /// open row must still mark it, and the chain event log must say whose words it is.
    fn joins_twin(&self, p: &Profile) -> bool {
        let row = &self.row;
        let content = match &row.writer.cause {
            Some(c) => {
                if let Some(open) = cause_twin(&self.content, c) {
                    let at = self.path.display();
                    eprintln!("already open on {at} by cause {}: {}", c.id, open.trim());
                    return true;
                }
                std::borrow::Cow::Owned(other_causes_out(&self.content, c))
            }
            None => std::borrow::Cow::Borrowed(self.content.as_str()),
        };
        if !refuse_twin(&self.path, &content, row.text, row.writer.key.as_deref()) {
            return false;
        }
        if self.want.is_some_and(crate::projects::human_channel) && row.lane == Lane::Agent {
            let (path, content) = (&self.path, &self.content);
            if let Err(e) =
                stamp_twin_requested(p, path, content, row.text, row.name, row.lane, self.want)
            {
                eprintln!("could not mark the open row #requested: {e}");
            }
        }
        true
    }
}

impl Draft<'_> {
    /// Whether the add exits 3 with nothing written: the row twins an open one, files again one
    /// the human dropped, or is owned by another live item.
    fn refused(&self, p: &Profile) -> bool {
        self.joins_twin(p)
            || self.refiles_human_drop()
            || owned_elsewhere(self.row.name, &self.content, self.row.writer)
    }

    /// The row as stamped for its board, its details under it, tagged for a want on the agent lane.
    fn stamped_rows(&self, p: &Profile) -> Result<Vec<String>> {
        let row = &self.row;
        let marker: Vec<String> = row.writer.cause.iter().flat_map(Cause::tokens).collect();
        let rows = NewRows {
            texts: &[row.text.to_string()],
            to: self.to,
            cur: self.cur,
            marker: &marker,
            details: row.details,
        };
        let block = new_rows(p, row.name, &self.proj_dir, &rows)?;
        let mut block = crate::agent_sheet::stamp_owner(block, row.lane);
        if self.want.is_some() && row.lane == Lane::Agent {
            block[0] = md::add_tag(&block[0], WANT_TAG);
        }
        Ok(block)
    }

    /// Whether the row files again one the human dropped ([`human_dropped_twin`]), refused (exit 3)
    /// unless the words are the human's: a person at a terminal, or a human `--want` channel.
    fn refiles_human_drop(&self) -> bool {
        if self.row.writer.person || self.want.is_some_and(crate::projects::human_channel) {
            return false;
        }
        let Some((at, row)) =
            human_dropped_twin(&self.proj_dir, &self.path, &self.content, self.row.text)
        else {
            return false;
        };
        eprintln!(
            "the human dropped this row on {}: {}; only the human files it again, so nothing was added",
            at.display(),
            row.trim()
        );
        true
    }
}

/// `d`'s row, built and held to the board's grammar: an inboxing writer's goes to the outbox, and
/// any other meets the system list, the gate and a session's own checks before it is written.
fn propose(
    p: &Profile,
    log: &Logger,
    d: &Draft,
    systems: Option<&str>,
    inbox: bool,
) -> Result<i32> {
    let &Intake {
        name,
        text,
        lane,
        writer,
        ..
    } = &d.row;
    let block = d.stamped_rows(p)?;
    // A session's own row is held to the board's grammar (type, title length, id), as triage's is.
    let grammar = writer.held_to_grammar() && lane == Lane::Agent;
    if let Some(why) = projects::row_findings(&block.join("\n"), grammar).first() {
        bail!("{why}, so nothing was added");
    }
    note_refused(writer, inbox);
    if let Some(rc) = board_or_nothing(p, d, &block[0], inbox)? {
        return Ok(rc);
    }
    if let Some(rc) = keyed_earlier(p, writer, name, text)? {
        return Ok(rc);
    }
    if inbox {
        return outboxed(p, log, d, &block);
    }
    let canon = d
        .proj_dir
        .file_name()
        .map_or(name.into(), |n| n.to_string_lossy());
    if writer.checks_epic_system() {
        refuse_unknown_system(text, &canon, systems)?;
    }
    if let Some(rc) = inbox_unready(p, log, d, &block)? {
        return Ok(rc);
    }
    if let Some(rc) = intake_refusal(p, &canon, &block[0], writer, lane, d.want)? {
        return Ok(rc);
    }
    // On either lane: a session's epic goes to the human sheet and still meets the epic checks.
    if writer.held_to_grammar() {
        session_grammar(&block[0])?;
    }
    if let Some(bin) = systems {
        let texts = [text.to_string()];
        if let Some(linked) = link_standing(p, log, name, &d.proj_dir, &texts, bin)? {
            let text = &linked[0];
            return file(p, log, &Intake { text, ..d.row }, None);
        }
    }
    write_row(p, log, d, block)
}

/// A `--board-only` row bound for the outbox that the intake gate refuses, judged as inbox-triage
/// judges the line ([`crate::gate::kind_refusal`], then [`crate::gate::refusal`], both lifted by
/// [`crate::gate::pass_admits`]): refused with
/// [`crate::gate::EXIT_GATED`] and nothing written, so a red below the gate sends no outbox line
/// (about 996 a day, none filed). A self-filing writer meets the gate in
/// [`intake_refusal`] instead.
fn board_or_nothing(p: &Profile, d: &Draft, row: &str, inbox: bool) -> Result<Option<i32>> {
    let writer = d.row.writer;
    if !(writer.board_only && inbox && d.row.lane == Lane::Agent) {
        return Ok(None);
    }
    let canon = d
        .proj_dir
        .file_name()
        .map_or(d.row.name.into(), |n| n.to_string_lossy());
    // The kind check first, as triage would meet the line (filing.rs followup_refusal): a carried
    // origin and shepherd's shared-red row skip it, and a pass lifts both checks.
    if writer.files_shared_red(row) {
        return Ok(None);
    }
    let carried = writer.carried() && crate::admission::exempt(crate::admission::GATE_HAND_TOOL);
    let why = match crate::gate::kind_refusal(&canon, row, d.want).filter(|_| !carried) {
        Some(why) => why,
        None => match crate::gate::refusal(&canon, row, d.want)? {
            Some(why) => why,
            None => return Ok(None),
        },
    };
    if crate::gate::pass_admits(p, writer.from.as_deref(), row) {
        return Ok(None);
    }
    eprintln!("{why}; it is --board-only, so it was not sent to the outbox either");
    Ok(Some(crate::gate::EXIT_GATED))
}

/// Send `d`'s row, stamped as `block`, to the outbox: a session's row is no row yet, and
/// inbox-triage checks it there against the board. Only the writers `Writer` lets through file now;
/// a `--want` rides on the outbox line, and triage files it as that want (`gate::carried_want`). A
/// brief over the judge's limit is said here, since its writer is gone when triage files the row.
fn outboxed(p: &Profile, log: &Logger, d: &Draft, block: &[String]) -> Result<i32> {
    if d.to.is_some() {
        bail!("--to is not kept on a follow-up that goes to the outbox, so nothing was added");
    }
    let rc = inbox_followup(p, log, &d.row, d.want)?;
    warn_long(open_rows(block));
    Ok(rc)
}

/// An untyped add on the human lane: it waits in the sheet's `## Inbox` for `ptask file`, its
/// `--to` as a version tag and its details under it, and records `added` with its `--want`.
fn inbox_untyped(
    p: &Profile,
    log: &Logger,
    proj_dir: &Path,
    asked: &Intake,
    to: Option<V>,
    want: Option<&str>,
) -> Result<i32> {
    let line = format!("- [ ] {}", asked.text.trim());
    let block = inbox_block(p, log, proj_dir, asked, line, to, "")?;
    let mut ev = crate::ingest::Event::row("added", asked.name, "", Lane::Human.name(), &block[0]);
    ev.want = want.map(str::to_string);
    crate::ingest::record(p, &ev);
    Ok(0)
}

/// Put `line` in the `## Inbox` of `row`'s project with its `--to` as a version tag and the row's
/// details under it, log it (`note` after the project) and print it; the block it wrote.
fn inbox_block(
    p: &Profile,
    log: &Logger,
    proj_dir: &Path,
    row: &Intake,
    mut line: String,
    to: Option<V>,
    note: &str,
) -> Result<Vec<String>> {
    let name = row.name;
    if let Some(v) = to {
        line = md::add_tag(&line, &projects::fmt_version(v));
    }
    let mut block = vec![line];
    block.extend(md::detail_lines("", row.details));
    let (path, _) = inbox_put(p, proj_dir, name, &block)?;
    log.info(
        "ptask",
        &format!("inboxed in {} ({name}){note}", path.display()),
    );
    println!("inbox: {}", block.join("\n"));
    Ok(block)
}

/// The door (agent-queue/docs/board.md "Board contract") for `d`'s stamped `block`: an agent-lane row that is not
/// ready ([`unready`]) waits in the project's `## Inbox` as the writer typed it, with `#agent` so
/// a filing puts it on the board once it is shaped, its `--to` as a version tag and its details
/// under it. The why goes to stderr and to a `refused` intake event, and the exit is
/// [`EXIT_INBOXED`], as for a row sent to the outbox; None when the row may go on.
fn inbox_unready(p: &Profile, log: &Logger, d: &Draft, block: &[String]) -> Result<Option<i32>> {
    let name = d.row.name;
    let Some((_, why)) = unready_block(d.row.lane, block) else {
        return Ok(None);
    };
    let line = md::add_tag(&format!("- [ ] {}", d.row.text), "#agent");
    let line = stamped(d.row.writer.cause.as_ref(), line);
    let note = format!(": not ready: {why}");
    let held = inbox_block(p, log, &d.proj_dir, &d.row, line, d.to, &note)?;
    record_refusal(p, name, &held[0], &why);
    eprintln!(
        "not ready for the agent board ({why}), so it waits in {name}'s Inbox (agent-queue/docs/board.md \"Board contract\")"
    );
    warn_long(open_rows(block));
    Ok(Some(EXIT_INBOXED))
}

/// Write `d`'s checked `block` on its sheet, print it and record its `added` event.
fn write_row(p: &Profile, log: &Logger, d: &Draft, block: Vec<String>) -> Result<i32> {
    let row = &d.row;
    // Checked once the row is final: a standing row's linked add reports it itself.
    let overlaps = super::overlap::overlap(p, row.name, row.text, row.writer);
    // A frozen release window takes a new row only through its interrupt lane (window::route).
    let block = crate::window::admit(&d.proj_dir, d.cur, block);
    let new = md::insert_under_heading(&d.content, sheet::TASKS, &block);
    write_sheet(&d.path, &new)?;
    note_ids(&d.proj_dir, &block)?;
    log.info(
        "ptask",
        &format!("added to {} ({})", d.path.display(), row.name),
    );
    let mut ev = added_event(row.writer, row.name, row.lane, &block[0], d.want);
    ev.overlaps = overlaps;
    crate::ingest::record(p, &ev);
    for l in &block {
        println!("{l}");
    }
    warn_long(open_rows(&block));
    Ok(0)
}

/// The `added` event of a row `writer` files on `lane`: only [`file`] writes one for a board row.
fn added_event(
    writer: &Writer,
    name: &str,
    lane: Lane,
    row: &str,
    want: Option<&str>,
) -> crate::ingest::Event {
    let mut ev = crate::ingest::Event::row("added", name, "", lane.name(), row);
    ev.want = want.map(str::to_string);
    ev.origin = writer.name.clone().filter(|_| lane == Lane::Agent);
    ev.why = writer.added_why();
    ev
}
