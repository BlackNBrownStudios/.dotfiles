//! The one intake path to a board (ar-7422, plan jaunty-dancing-goblet P2): [`file`] writes every
//! row a `ptask add` or an outbox line becomes, for every writer. Its `added` event is built only
//! here ([`added_event`] is private to this module), so a row on a board came through it.

use super::*;

/// The one intake path: every `ptask add` and every outbox line `notes outbox file` files comes
/// here, whoever writes it, with the systems command named (a test points it at a stub), or None
/// once the row has its link, so the second pass never looks it up again.
///
/// Who writes decides only where the row goes ([`Writer`]): the person, an ingest runner or an
/// ingest-bypass red files now; any other writer's row, on either lane and an epic too, waits in
/// the outbox as `[#agent] #p:<name> #from/<writer> [#want/<channel>] <text>` and the command
/// exits [`EXIT_INBOXED`] while inbox-triage reads it, and is filed here at once, gated and capped
/// as triage would, while it is off ([`Writer::self_files`]). That switch is the only branch.
/// Twin refusals (exit 3) come first; a self-filing writer's or triage's epic names a system, and
/// a row like one a live queue item holds is reported as `overlaps <slug>`, never refused.
#[allow(clippy::too_many_arguments)]
pub(crate) fn file(
    p: &Profile,
    log: &Logger,
    name: &str,
    text: &str,
    details: &[String],
    to_arg: Option<&str>,
    want_arg: Option<&str>,
    lane: Lane,
    writer: &Writer,
    systems: Option<&str>,
) -> Result<i32> {
    let typed = text.trim();
    let lane = writer.epic_lane(typed, lane);
    refuse_carried_origin(typed)?;
    // A stamped row's text is its first line and any later lines go before its details, so
    // the tags and id marker land on the row line, the only line a pick or the board reads.
    let (text, more) = typed.split_once('\n').unwrap_or((typed, ""));
    let text = text.trim_end();
    if text.is_empty() {
        bail!("nothing to add (provide task text)");
    }
    let mut row_details = details.to_vec();
    if !more.trim().is_empty() {
        row_details.insert(0, md::dedent(more));
    }
    let want = want_arg.map(projects::want_channel).transpose()?;
    let proj_dir = projects::project_dir(p, name)?;
    let to = to_arg.map(parse_to).transpose()?;
    let cur = open_version_for(&lane.dir(&proj_dir));
    if let Some(v) = to {
        refuse_behind(v, cur)?;
    }
    // Who writes decides first: a row from an inboxing writer, on either lane and an epic too,
    // is a proposal for inbox-triage, and only a direct agent-lane write is refused an epic.
    let inbox = writer.inboxes();
    if !inbox {
        refuse_epic_on_board(lane, &[text])?;
    }
    if lane == Lane::Agent && !projects::is_typed(text) {
        bail!("'{text}' is not `type(area): title` (README \"The task row\"); the agent board takes typed rows only, so nothing was added");
    }
    let path = ensure_lane_sheet(p, &proj_dir, name, lane)?;
    let content = fs::read_to_string(&path)?;
    if lane == Lane::Human && !projects::is_typed(text) {
        return inbox_untyped(p, log, &proj_dir, name, typed, to, details, want);
    }
    if refuse_twin(&path, &content, text, writer.key.as_deref()) {
        // A human's want that joins an open row must still mark it, and the ingest record must say whose
        // words it is: dropped here the row counted against the project share (ar-6060).
        if want.is_some_and(crate::projects::human_channel) && lane == Lane::Agent {
            if let Err(e) = stamp_twin_requested(p, &path, &content, text, name, lane, want) {
                eprintln!("could not mark the open row #requested: {e}");
            }
        }
        return Ok(3);
    }
    let texts = [text.to_string()];
    let mut block = new_rows(p, name, &proj_dir, &texts, to, cur, &[], &row_details)?;
    if want.is_some() && lane == Lane::Agent {
        block[0] = md::add_tag(&block[0], WANT_TAG);
    }
    // A session's own row is held to the board's grammar (type, title length, id), as triage's is.
    let grammar = writer.held_to_grammar() && lane == Lane::Agent;
    if let Some(why) = projects::row_findings(&block.join("\n"), grammar).first() {
        bail!("{why}, so nothing was added");
    }
    note_refused(writer, inbox);
    if let Some(rc) = keyed_earlier(p, writer, name, text)? {
        return Ok(rc);
    }
    // A session's row is no row yet: the outbox holds it for inbox-triage, which checks it
    // against the board. Only the writers `Writer` lets through file now; a `--want` rides on
    // the outbox line and lets no automated writer past.
    if inbox {
        if to.is_some() {
            bail!("--to is not kept on a follow-up that goes to the outbox, so nothing was added");
        }
        return inbox_followup(p, log, writer, name, lane, text, want, &row_details);
    }
    let canon = proj_dir
        .file_name()
        .map_or(name.into(), |n| n.to_string_lossy());
    if writer.checks_epic_system() {
        refuse_unknown_system(text, &canon, systems)?;
    }
    if let Some(rc) = intake_refusal(p, &canon, &block[0], writer, lane, want)? {
        return Ok(rc);
    }
    // On either lane: a session's epic goes to the human sheet and still meets the epic checks.
    if writer.held_to_grammar() {
        session_grammar(&block[0])?;
    }
    if let Some(bin) = systems {
        if let Some(linked) = link_standing(p, log, name, &proj_dir, &[text.to_string()], bin)? {
            return file(
                p,
                log,
                name,
                &linked[0],
                &row_details,
                to_arg,
                want_arg,
                lane,
                writer,
                None,
            );
        }
    }
    // Checked once the row is final: a standing row's linked add above reports it itself.
    let overlaps = super::overlap::overlap(p, name, text, writer);
    // A frozen release window takes a new row only through its interrupt lane (window::route).
    let block = crate::window::admit(&proj_dir, cur, block);
    let new = md::insert_under_heading(&content, sheet::TASKS, &block);
    write_sheet(&path, &new)?;
    note_ids(&proj_dir, &block)?;
    log.info("ptask", &format!("added to {} ({name})", path.display()));
    let mut ev = added_event(writer, name, lane, &block[0], want);
    ev.overlaps = overlaps;
    crate::ingest::record(p, &ev);
    for l in &block {
        println!("{l}");
    }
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
