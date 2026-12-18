//! moving, finishing, reopening, tagging and dropping rows

use super::*;

/// `notes ptask <name> move <query> --to vX.Y.Z` - aim the first open task matching `<query>`
/// at `<ver>`. The row stays where it is; only its tag changes.
///
/// The verb that splits a pile into a roadmap, and the one the release gate points at: a
/// version that still has open work does not close, so either finish the task or say
/// explicitly which version it belongs to instead.
pub fn move_task(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    to: &str,
    lane: Lane,
    writer: &Writer,
) -> Result<i32> {
    let proj = projects::project_dir(p, name)?;
    let dir = lane.dir(&proj);
    let Some(path) = task_sheet(&dir) else {
        bail!("'{name}' has no task sheet yet — add one with `notes ptask {name} add \"…\"`");
    };
    let content = fs::read_to_string(&path)?;
    let to = parse_to(to)?;
    let cur = version_in(&dir, &content);
    refuse_behind(to, cur)?;

    let Some((new, was, line)) = retarget(&content, pick, to, cur) else {
        eprintln!(
            "no open task matches '{pick}' outside {} in {name}",
            projects::fmt_version(to)
        );
        return Ok(1);
    };
    if Some(to) != cur {
        crate::window::refuse_held(&proj, cur, &was, writer, "moving")?;
    }
    crate::window::refuse_queued(&proj, &was, writer, "moving")?;
    write_sheet(&path, &new)?;
    let to_s = projects::fmt_version(to);
    log.info(
        "ptask",
        &format!("moved to {to_s} in {} ({name})", path.display()),
    );
    let mut ev = crate::ingest::Event::row("placed", name, "", lane.name(), &line);
    ev.why = Some(to_s.clone());
    crate::ingest::record(p, &ev);
    println!("moved {}\n  -> {to_s}", line.trim());
    Ok(0)
}

/// Pure core of the same-sheet `move`: retag the first open row matching `pick` that does not
/// already belong to `to`. Returns `(new_content, line_as_it_was, retagged_line)`, or `None` when nothing
/// outside the target matches, so a move onto its own version is a clear no-op. An untagged
/// epic belongs to no release ([`crate::epics::in_some_version`]), so aiming it at the open
/// version by id or exact line tags it; a words pick still skips it there, so a loose query
/// cannot tag an epic above the row it meant.
pub(super) fn retarget(
    content: &str,
    pick: &Pick,
    to: V,
    cur: Option<V>,
) -> Option<(String, String, String)> {
    let aim = |l: &str| project_sweep::retag(l.trim_end(), to, Some(to) == cur).0;
    let named = !matches!(pick, Pick::Words(_));
    let (new, matched) = md::edit_first_in_section(
        content,
        sheet::TASKS,
        |l| {
            pick.hits(l)
                && (sheet::version_of(l, cur) != Some(to)
                    || (named && !crate::epics::in_some_version(l)))
        },
        |l| Some(aim(l)),
    )?;
    let aimed = aim(&matched);
    Some((new, matched, aimed))
}

/// The first open row matching `pick`, in sheet order.
pub(super) fn find_open(content: &str, pick: &Pick) -> Option<String> {
    sheet::open_rows(content)
        .into_iter()
        .find(|(_, l)| pick.hits(l))
        .map(|(_, l)| l.trim_end().to_string())
}

/// `notes ptask <src> move <query> --project <dest> [--to vX.Y.Z]` - move the first open
/// row matching `<query>` off SRC's sheet and onto DEST's, aimed at the release `--to` names.
/// How a catch-all sheet gets split into per-project ones without hand-editing.
///
/// DEST resolves through `projects::project_dir` like every other name here, so it may live
/// in another profile. `--agent` works because both ends go through the same `lane_dir`:
/// agent sheet to agent sheet.
///
/// The row's open children (`#of/<its id>`) stay on SRC, where no row may name a parent on
/// DEST, so they are settled first as `drop` settles them: refused, unless `children` moves
/// them under a row of SRC or drops them. Left alone, one closed on DEST (ucp-2590, dup-closed
/// after its move) strands them under a closed parent no close of DEST can see (ar-6522).
#[allow(clippy::too_many_arguments)]
pub fn move_to_project(
    p: &Profile,
    log: &Logger,
    src: &str,
    dest: &str,
    pick: &Pick,
    to: Option<&str>,
    lane: Lane,
    writer: &Writer,
    children: Option<&Children>,
) -> Result<i32> {
    let src_dir = lane_dir(p, src, lane)?;
    let dest_dir = lane_dir(p, dest, lane)?;
    let Some(src_sheet) = task_sheet(&src_dir) else {
        bail!("'{src}' has no task sheet yet - nothing to move");
    };
    let Some(dest_sheet) = task_sheet(&dest_dir) else {
        let flag = if lane == Lane::Agent { " --agent" } else { "" };
        bail!("'{dest}' has no task sheet with a `## Tasks` to move into - add one with `notes ptask {dest}{flag} add \"...\"`");
    };
    // A move writes a row on DEST as an add would, so it is refused an epic on the board too,
    // and it takes the row out of SRC's open sprint.
    let src_content = fs::read_to_string(&src_sheet)?;
    if let Some(row) = find_open(&src_content, pick) {
        let brief = brief_of(&src_content, &row);
        door(p, dest, lane, &row, &brief, &format!("moved to {dest}"))?;
        let what = format!("moving to {dest}");
        let src_proj = projects::project_dir(p, src)?;
        crate::window::refuse_held(
            &src_proj,
            version_in(&src_dir, &src_content),
            &row,
            writer,
            &what,
        )?;
        crate::window::refuse_queued(&src_proj, &row, writer, &what)?;
    }
    let held = row_ids(&projects::project_dir(p, dest)?);
    // Every refusal of the move itself comes before a child is written.
    let lifted = || plan_move(&src_sheet, &dest_sheet, pick, to, &held);
    let mut moved = lifted()?;
    if moved.is_some() {
        settle_left_children(p, log, src, dest, pick, lane, children)?;
        // Read again: settling the children may have rewritten the source sheet.
        moved = lifted()?;
    }
    let Some(moved) = moved else {
        eprintln!("no open task matches '{pick}' in {src}");
        return Ok(1);
    };
    transfer(&src_sheet, &dest_sheet, &moved)?;
    log.info(
        "ptask",
        &format!(
            "moved from {} ({src}) to {} ({dest})",
            src_sheet.display(),
            dest_sheet.display()
        ),
    );
    crate::ingest::record(
        p,
        &crate::ingest::Event::row("rehomed", src, dest, lane.name(), &moved.line),
    );
    println!("moved {}\n  {src} -> {dest}", moved.line.trim());
    if let Some(id) = md::row_id(&moved.line) {
        let org = projects::project_org(p, dest);
        if org.is_none() {
            eprintln!("note: {dest} resolves to no configured profile, so a queue item's profile: is left as it was");
        }
        rehome_items(REHOME_BIN, &id, src, dest, org.as_deref(), lane);
    }
    if let Some(id) = &moved.unlinked {
        // Kept in the journal log, so a child moved ahead of its epic can be linked again.
        let why = format!("dropped #of/{id}: it names no row in {dest}");
        log.info("ptask", &format!("{} {why}", moved.line.trim()));
        println!("  {why}");
    }
    Ok(0)
}

/// `notes ptask <name> lane <agent|human> <id>` - move the open row with that id to the other
/// lane of the same project: off the human sheet once it is agent work (an answered ask, a
/// Board Start), or onto it when only the human can do it (dispatch's sheet exit). The row keeps
/// its id, tags, details and children, since ids are per project across both lanes; only its
/// `#v` tag stays too, since the release it aims at is the project's, not the lane's. It is not
/// intake or a sprint change: the row is already filed and stays in its release, so the
/// per-project pause, a frozen sprint and the twin check do not apply. An active queue item on the
/// row is re-pointed to the new lane (`agent-queue rehome --lane`). Before it, a lane change was
/// a copy plus a drop under a new id, and the copy was refused while intake was held (ar-7495).
pub fn move_lane(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    to: Lane,
    details: &[String],
) -> Result<i32> {
    if !md::is_row_id(id) {
        bail!("lane takes a row id such as ar-142, not '{id}'");
    }
    let from = to.other();
    let proj = projects::project_dir(p, name)?;
    if crate::agent_sheet::one_sheet(&proj) {
        return relane(p, log, name, (&proj, id), (from, to), details);
    }
    let (Some(src_sheet), Some(dest_sheet)) =
        (task_sheet(&from.dir(&proj)), task_sheet(&to.dir(&proj)))
    else {
        bail!("'{name}' needs both a human sheet and an agent board to move a row between them");
    };
    let pick = Pick::new(id, false)?;
    let src_content = fs::read_to_string(&src_sheet)?;
    let Some(row) = find_open(&src_content, &pick) else {
        let here = fs::read_to_string(&dest_sheet)?;
        if find_open(&here, &pick).is_some() {
            println!("{id} is already on the {} lane", to.name());
            return Ok(0);
        }
        eprintln!("no open task {id} on {name}'s {} lane", from.name());
        return Ok(1);
    };
    let brief = [brief_of(&src_content, &row), details.to_vec()].concat();
    door(p, name, to, &row, &brief, "moved to the agent lane")?;
    let dest_content = fs::read_to_string(&dest_sheet)?;
    let Some(moved) = lift_lane(&src_content, &dest_content, &pick, to, details)? else {
        eprintln!("no open task {id} on {name}'s {} lane", from.name());
        return Ok(1);
    };
    transfer(&src_sheet, &dest_sheet, &moved)?;
    log.info(
        "ptask",
        &format!(
            "moved {id} from {} to {} ({name})",
            src_sheet.display(),
            dest_sheet.display()
        ),
    );
    lane_moved(p, name, id, from, to, &moved.line);
    Ok(0)
}

/// [`move_lane`] on a [`crate::agent_sheet::one_sheet`] project: both lanes are one file, so the
/// row stays where it is and its `#owner/` becomes `to`'s, with `details` added to its brief.
fn relane(
    p: &Profile,
    log: &Logger,
    name: &str,
    (proj, id): (&Path, &str),
    (from, to): (Lane, Lane),
    details: &[String],
) -> Result<i32> {
    let Some(sheet) = task_sheet(proj) else {
        bail!("'{name}' has no task sheet");
    };
    let pick = Pick::new(id, false)?;
    let content = fs::read_to_string(&sheet)?;
    let Some(row) = find_open(&content, &pick) else {
        eprintln!("no open task {id} on {name}'s sheet");
        return Ok(1);
    };
    if crate::agent_sheet::owner_or(&row, Lane::Human) == to {
        println!("{id} is already on the {} lane", to.name());
        return Ok(0);
    }
    let brief = [brief_of(&content, &row), details.to_vec()].concat();
    door(p, name, to, &row, &brief, "moved to the agent lane")?;
    let Some((new, line)) = relane_in(&content, &pick, to, details) else {
        eprintln!("no open task {id} on {name}'s sheet");
        return Ok(1);
    };
    write_sheet(&sheet, &new)?;
    log.info(
        "ptask",
        &format!(
            "owner of {id} -> {} in {} ({name})",
            to.name(),
            sheet.display()
        ),
    );
    lane_moved(p, name, id, from, to, &line);
    Ok(0)
}

/// Pure core of [`relane`]: `content` with the open row `pick` names owned by `to` and `details`
/// added at the end of its brief, plus its new line. None when no open row matches.
pub(crate) fn relane_in(
    content: &str,
    pick: &Pick,
    to: Lane,
    details: &[String],
) -> Option<(String, String)> {
    let lines: Vec<&str> = content.lines().collect();
    let span = md::section_span(&lines, sheet::TASKS)?;
    let i = span
        .clone()
        .find(|&i| md::is_open_task(lines[i]) && pick.hits(lines[i]))?;
    let line = retag(lines[i].trim_end(), &[to.owner_tag()], &[]);
    let indent = &lines[i][..lines[i].len() - lines[i].trim_start().len()];
    // The new detail lines close its own brief, above any child row.
    let end = md::brief_end(&lines, i);
    let at = (i + 1..end).find(|&j| md::is_task(lines[j])).unwrap_or(end);
    let mut out: Vec<String> = lines[..i].iter().map(|l| l.to_string()).collect();
    out.push(line.clone());
    out.extend(lines[i + 1..at].iter().map(|l| l.to_string()));
    out.extend(md::brief_lines(indent, details));
    out.extend(lines[at..].iter().map(|l| l.to_string()));
    let mut joined = out.join("\n");
    if content.ends_with('\n') {
        joined.push('\n');
    }
    Some((joined, line.trim().to_string()))
}

/// After [`move_lane`] wrote both sheets: record the move, say it, and re-point the row's
/// active queue item to the new lane.
fn lane_moved(p: &Profile, name: &str, id: &str, from: Lane, to: Lane, line: &str) {
    crate::ingest::record(
        p,
        &crate::ingest::Event::row("rehomed", name, name, to.name(), line),
    );
    println!("moved {}\n  {} -> {}", line.trim(), from.name(), to.name());
    let org = projects::project_org(p, name);
    rehome_items(REHOME_BIN, id, name, name, org.as_deref(), to);
}

/// Pure core of [`move_lane`]: the open row `pick` names, with its detail lines and child rows,
/// cut from `src` and put under `dest`'s `## Tasks`, plus `details` as new detail lines. Its `#v`
/// tag and `#of/` parent stay, since both lanes are one project. An `#owner/` tag it carries
/// becomes `to`'s, so the row's owner never disagrees with the lane it was moved to.
pub(super) fn lift_lane(
    src: &str,
    dest: &str,
    pick: &Pick,
    to: Lane,
    details: &[String],
) -> Result<Option<Lifted>> {
    if !sheet::has_tasks(dest) {
        bail!("no `## Tasks` section on the destination sheet");
    }
    let Some((cut, line, mut block)) =
        md::cut_first_block_in_section(src, sheet::TASKS, |l| pick.hits(l))
    else {
        return Ok(None);
    };
    let line = line.trim();
    let line = if crate::agent_sheet::owner_words(line).is_empty() {
        line.to_string()
    } else {
        retag(line, &[to.owner_tag()], &[])
    };
    block.extend(md::detail_lines("", details));
    let mut landed = vec![line.clone()];
    landed.extend(block);
    Ok(Some(Lifted {
        src: cut,
        dest: md::insert_under_heading(dest, sheet::TASKS, &landed),
        line,
        unlinked: None,
    }))
}

/// `notes ptask <name> owner <id> <human|agent>`: who does the open row with this id, as its
/// `#owner/` tag ([`tag`], which replaces the one it had), on whichever sheet holds it. Nothing
/// moves between files: the feed's `lane` follows the tag (plan ar-7683).
pub fn set_owner(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    who: Lane,
    writer: &Writer,
) -> Result<i32> {
    if !md::is_row_id(id) {
        bail!("owner takes a row id such as ar-142, not '{id}'");
    }
    let proj = projects::project_dir(p, name)?;
    let pick = Pick::new(id, false)?;
    let holds = |lane: Lane| {
        task_sheet(&lane.dir(&proj))
            .and_then(|s| fs::read_to_string(s).ok())
            .is_some_and(|c| find_open(&c, &pick).is_some())
    };
    let Some(lane) = [Lane::Human, Lane::Agent].into_iter().find(|&l| holds(l)) else {
        eprintln!("no open task {id} on {name}'s sheets");
        return Ok(1);
    };
    tag(p, log, name, &pick, &[who.owner_tag()], &[], lane, writer)
}

/// Settle the open children of the row a move to `dest` takes off `src`, which stay on `src`
/// (see [`move_to_project`]): with no `children`, any open one refuses the move.
pub(super) fn settle_left_children(
    p: &Profile,
    log: &Logger,
    src: &str,
    dest: &str,
    pick: &Pick,
    lane: Lane,
    children: Option<&Children>,
) -> Result<()> {
    let stamp = format!("dropped: its parent moved to {dest}");
    let close = |l: &str| md::add_marker(&closed(l), &stamp);
    let check = |_: &str| Ok(());
    settle_children(
        p,
        log,
        src,
        pick,
        lane,
        children,
        ("dropped", &stamp, &close, &check),
        false,
    )
}

pub(super) const REHOME_BIN: &str = "agent-queue";

/// Run `agent-queue rehome <id> --from <src> --board <dest> [--profile <org>] --lane <lane>` after a move:
/// the row keeps its id, so an active queue item working it still names the board it left, and
/// its close, mark and un-start acted there (ar-5938). The move already landed, so a run that
/// fails only says so, with the command to run by hand.
pub(super) fn rehome_items(
    bin: &str,
    id: &str,
    src: &str,
    dest: &str,
    org: Option<&str>,
    lane: Lane,
) {
    let mut args = vec![
        "rehome".to_string(),
        id.to_string(),
        "--from".to_string(),
        src.to_string(),
        "--board".to_string(),
        dest.to_string(),
        "--lane".to_string(),
        lane.name().to_string(),
    ];
    if let Some(org) = org {
        args.extend(["--profile".to_string(), org.to_string()]);
    }
    match std::process::Command::new(bin).args(&args).output() {
        Ok(o) if o.status.success() => {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                println!("  {line}");
            }
        }
        Ok(o) => eprintln!(
            "queue item not re-pointed ({bin} rehome exited {}: {}); run: {bin} {}",
            o.status,
            String::from_utf8_lossy(&o.stderr).trim(),
            args.join(" ")
        ),
        Err(e) => eprintln!(
            "queue item not re-pointed ({bin}: {e}); run: {bin} {}",
            args.join(" ")
        ),
    }
}

/// The ids of every row a project holds: its human sheet, its agent board and both lanes'
/// `versions/` notes, the rows `notes doctor`'s tree (`epics::Index::of`) reads, so an `#of/`
/// naming one of them is never dangling there.
pub(super) fn row_ids(dir: &Path) -> HashSet<String> {
    let mut files = Vec::new();
    for lane in [dir.to_path_buf(), projects::agent_dir(dir)] {
        files.extend(task_sheet(&lane));
        files.extend(
            projects::version_notes(&lane.join("versions"))
                .into_iter()
                .map(|(_, p)| p),
        );
    }
    files
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .flat_map(|t| t.lines().filter_map(md::row_id).collect::<Vec<_>>())
        .collect()
}

/// What a cross-project move did: both sheets' new text and the row as it landed.
#[derive(Debug)]
pub(super) struct Lifted {
    pub(super) src: String,
    pub(super) dest: String,
    pub(super) line: String,
    /// The `#of/` parent the row lost: it names no row in the destination.
    pub(super) unlinked: Option<String>,
}

/// Read half of a cross-project move: both sheets read and both edits computed, every refusal and no
/// write. `None` on no match.
pub(super) fn plan_move(
    src_sheet: &Path,
    dest_sheet: &Path,
    pick: &Pick,
    to: Option<&str>,
    held: &HashSet<String>,
) -> Result<Option<Lifted>> {
    if same_sheet(src_sheet, dest_sheet) {
        bail!(
            "source and destination are the same sheet - use `move --to <VERSION>` to change release"
        );
    }
    let src = fs::read_to_string(src_sheet)?;
    let dest = fs::read_to_string(dest_sheet)?;
    let to = to.map(parse_to).transpose()?;
    let dest_cur = dest_sheet.parent().and_then(open_version_for);
    if let Some(v) = to {
        refuse_behind(v, dest_cur)?;
    }
    lift_into(&src, &dest, pick, to, dest_cur, held)
}

/// Write half of `move_to_project`: both edits [`plan_move`] computed.
///
/// The DEST is written first and the SRC second, because if the second write fails the row
/// then exists on BOTH sheets (a duplicate you can see and `rm`) rather than on NEITHER (a
/// task silently gone).
pub(super) fn transfer(src_sheet: &Path, dest_sheet: &Path, moved: &Lifted) -> Result<()> {
    write_sheet(dest_sheet, &moved.dest)?;
    write_sheet(src_sheet, &moved.src).map_err(|e| {
        anyhow::anyhow!(
            "{e}\n  the row was ADDED to {} but not removed from {} - `rm` it there",
            dest_sheet.display(),
            src_sheet.display()
        )
    })?;
    Ok(())
}

/// Pure core of a cross-project move: the first open row matching `query` in `src`, cut from
/// `src` and inserted into `dest`'s `## Tasks`. The source's `#v` tag means nothing on another
/// project's roadmap, so it goes unless `to` names one, and so does an `#of/` naming no row
/// in `held` (the destination's ids): it would dangle there, and `--link` files the row under
/// one of that project's epics. `None` on no match.
pub(super) fn lift_into(
    src: &str,
    dest: &str,
    pick: &Pick,
    to: Option<V>,
    dest_cur: Option<V>,
    held: &HashSet<String>,
) -> Result<Option<Lifted>> {
    // Refuse before looking at the source: a dest with no section to land in is the refusal,
    // whether or not the query would have matched.
    if !sheet::has_tasks(dest) {
        bail!("no `## Tasks` section on the destination sheet");
    }
    // The row's detail lines and child rows go with it: left behind, they would read as the
    // row above's.
    let Some((cut, line, block)) =
        md::cut_first_block_in_section(src, sheet::TASKS, |l| pick.hits(l))
    else {
        return Ok(None);
    };
    let line = line.trim_end().trim_start();
    let line = match to {
        Some(v) => project_sweep::retag(line, v, Some(v) == dest_cur).0,
        None => md::split_version(line).0,
    };
    let unlinked = crate::epics::parent_of(&line).filter(|id| !held.contains(id));
    let line = match &unlinked {
        Some(id) => md::drop_tag(&line, &format!("#of/{id}")),
        None => line,
    };
    let mut landed = vec![line.clone()];
    landed.extend(block);
    let grown = md::insert_under_heading(dest, sheet::TASKS, &landed);
    Ok(Some(Lifted {
        src: cut,
        dest: grown,
        line,
        unlinked,
    }))
}

/// `notes ptask <name> promote|demote <query>` - step the first matching task one release
/// sooner or later, the way `<leader>tP`/`tp` steps a priority.
///
/// `move --to vX.Y.Z` needs an absolute version typed out; a relative step costs nothing to
/// reach for, which is what makes splitting a pile across releases something you actually do.
/// The rungs are the open version and every release an open row is aimed at.
///
/// `promote` clamps at the open version and exits NON-ZERO there: the cockpit drives these
/// through fzf `execute-silent`, which discards stdout, so a zero exit would render "there is
/// nothing sooner" as silence.
pub fn step(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    dir: i32,
    lane: Lane,
    writer: &Writer,
) -> Result<i32> {
    let dir_word = if dir < 0 { "promote" } else { "demote" };
    let proj = projects::project_dir(p, name)?;
    let dir_proj = lane.dir(&proj);
    let Some(path) = task_sheet(&dir_proj) else {
        bail!("'{name}' has no task sheet yet - add one with `notes ptask {name} add \"...\"`");
    };
    let content = fs::read_to_string(&path)?;
    let cur = version_in(&dir_proj, &content)
        .ok_or_else(|| anyhow::anyhow!("{name}'s sheet has no `Version:` line"))?;
    let Some(line) = find_open(&content, pick) else {
        eprintln!("no open task matches '{pick}' in {name}");
        return Ok(1);
    };
    let at = sheet::version_of(&line, Some(cur)).unwrap_or(cur);
    let ladder = sheet::later_versions(&content, Some(cur));

    let Some(to) = project_sweep::step_version(cur, &ladder, at, dir) else {
        eprintln!(
            "'{}' is already in {} - nothing sooner than the open version",
            md::task_text(&line),
            projects::fmt_version(cur)
        );
        return Ok(1);
    };
    if to != cur {
        crate::window::refuse_held(&proj, Some(cur), &line, writer, &format!("{dir_word} of"))?;
    }
    crate::window::refuse_queued(&proj, &line, writer, &format!("{dir_word} of"))?;

    let (retagged, note) = project_sweep::retag(&line, to, to == cur);
    let Some((new, _)) =
        md::edit_first_in_section(&content, sheet::TASKS, |l| pick.hits(l), |_| Some(retagged))
    else {
        bail!("could not retag '{pick}'");
    };
    write_sheet(&path, &new)?;
    let (at_s, to_s) = (projects::fmt_version(at), projects::fmt_version(to));
    log.info(
        "ptask",
        &format!("{dir_word}d to {to_s} in {} ({name})", path.display()),
    );
    let mut ev = crate::ingest::Event::row("placed", name, "", lane.name(), &line);
    ev.why = Some(format!("{at_s} -> {to_s}"));
    crate::ingest::record(p, &ev);
    println!("{} {}", dir_word, md::task_text(&line));
    println!("  {at_s} -> {to_s}");
    if let Some(n) = note {
        println!("  {n}");
    }
    Ok(0)
}

/// `notes ptask <name> done <query> (--proof <ref> | --unverified "<why>")` — check off the
/// first open task matching `<query>`, and record WHY it counts as done.
///
/// Done needs evidence. A bare `done` is rejected because "closed" and "finished" drifted
/// apart everywhere they were allowed to: the roll gate above only means something if the
/// checkboxes it counts mean something. Two doors, deliberately:
///
/// - `--proof <ref>` — something checkable later: `pr:1142`, `run:<id>`, a URL. Stamped
///   into the line's marker comment beside any existing `id:`/`ask:` key.
/// - `--unverified "<why>"` — no checkable artifact exists. Also stamped, and visibly so,
///   because the failure mode of a proof field is not people lying in it, it is people
///   leaving it blank until it means nothing. The manual walk has the same
///   instinct: `n/a - <why>` mandatory rather than blank.
///
/// Either way the stamp stays on the row, which is what turns a pile of ticked boxes into an
/// evidence trail somebody can audit.
#[allow(clippy::too_many_arguments)]
pub fn done(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    proof: Option<&str>,
    unverified: Option<&str>,
    on: Option<&str>,
    lane: Lane,
    children: Option<&Children>,
) -> Result<i32> {
    let stamp = proof_stamp(proof, unverified)?;
    let day = close_day(on)?;
    if proof.is_some() {
        refuse_landed_as_proof(p, name, pick, lane, &stamp)?;
    }
    let on = done_token(day);
    let close = |l: &str| md::add_marker(&md::add_marker(&closed(l), &on), &stamp);
    let check = |row: &str| match proof {
        Some(_) => check_epic_proof(row, &stamp),
        None => Ok(()),
    };
    settle_children(
        p,
        log,
        name,
        pick,
        lane,
        children,
        ("done", &stamp, &close, &check),
        true,
    )?;
    let (code, matched) = edit(p, log, name, pick, "done", Some(&stamp), lane, |l| {
        Some(close(l))
    })?;
    close_spent_parents(
        p,
        log,
        name,
        matched.as_deref().and_then(crate::epics::parent_of),
        day,
        None,
    )?;
    Ok(code)
}

/// The day a close is stamped with: `--on <day>`, else today. A future day is refused: a close
/// is something that happened, and the pace counts read a later day as not yet closed.
pub(super) fn close_day(on: Option<&str>) -> Result<chrono::NaiveDate> {
    let today = chrono::Local::now().date_naive();
    let Some(raw) = on else { return Ok(today) };
    let day = chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("--on takes a day as YYYY-MM-DD, not '{raw}'"))?;
    if day > today {
        bail!("--on {raw} is in the future");
    }
    Ok(day)
}

/// `notes ptask <name> redate --on <day> <id>` - move a closed row's `done:` day. `done` takes
/// the day itself now; this is for a row an earlier writer stamped with the wrong one (the
/// credit backfill stamped its apply day). Only a closed row that already carries a `done:`
/// day is touched, and only that day changes.
pub fn redate(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    on: &str,
    dry_run: bool,
    lane: Lane,
) -> Result<i32> {
    let day = close_day(Some(on))?;
    if !md::is_row_id(id) {
        bail!("redate takes a row id such as ar-142, not '{id}'");
    }
    let Some((sheet, content)) = sheet_and_content(p, name, lane)? else {
        bail!("'{name}' has no task sheet yet");
    };
    let hit = |l: &str| {
        l.trim_start().starts_with("- [x]")
            && md::row_id(l).as_deref() == Some(id)
            && done_on(l).is_some()
    };
    let Some((new, matched)) = md::edit_first_in_section(&content, sheet::TASKS, hit, |l| {
        // Only inside the trailing marker: a title that quotes `done:<day>` stays as written.
        let old = md::marker_token(l, "done:")?;
        let at = l.rfind("<!--")?;
        let marker = l[at..].replacen(&format!("done:{old}"), &done_token(day), 1);
        Some(format!("{}{marker}", &l[..at]))
    }) else {
        eprintln!("no closed task with id {id} and a done day in {name}");
        return Ok(1);
    };
    if dry_run {
        let old = done_on(&matched).map(|d| d.to_string()).unwrap_or_default();
        println!("{id}\t{old}\t{day}");
        return Ok(0);
    }
    if new == content {
        println!("unchanged {}", matched.trim());
        return Ok(0);
    }
    write_sheet(&sheet, &new)?;
    log.info("ptask", &format!("redated in {} ({name})", sheet.display()));
    println!("redated {id} to {day}");
    Ok(0)
}

/// `notes ptask <name> reopen <id> --why "<why>"` - undo a false close: the closed row with that
/// id goes back to todo (`[ ]`), and what `done` or `drop` stamped on its marker comes off, so a
/// proof that was never its work stops reading as delivery (2026-11-07: ucp-1207 kept pr:652,
/// another repo's PR, after agent-land closed it from the wrong session). A row already archived
/// into its version note moves back onto its sheet. The why goes to the log, and the row's marker
/// takes a `reopened:<UTC second>` token ([`reopened_token`]). An id names one row
/// across both lanes (`next_id` never reuses one), so a row the other lane holds reopens there:
/// on 2026-11-12 `reopen ucp-1978` without `--agent` read only the human sheet and found nothing.
pub fn reopen(
    p: &Profile,
    log: &Logger,
    name: &str,
    id: &str,
    why: &str,
    lane: Lane,
) -> Result<i32> {
    if !md::is_row_id(id) {
        bail!("reopen takes a row id such as ar-142, not '{id}'");
    }
    let why = why.trim();
    if why.is_empty() {
        bail!("reopen needs --why: what made the close false");
    }
    let closed =
        |l: &str| l.starts_with("- [") && md::is_checked(l) && md::row_id(l).as_deref() == Some(id);
    let mut sheets = 0;
    for lane in [lane, lane.other()] {
        let Some((sheet, content)) = sheet_and_content(p, name, lane)? else {
            continue;
        };
        sheets += 1;
        let done = |verb: &str, row: &str, from: &Path| {
            log.info(
                "ptask",
                &format!("{verb} {id} in {} ({name}): {why}", from.display()),
            );
            let mut ev = crate::ingest::Event::row("reopened", name, "", lane.name(), row);
            ev.why = crate::ingest::set(Some(why));
            crate::ingest::record(p, &ev);
            println!("reopened {}", row.trim());
        };
        if let Some((row, brief)) = row_with_brief(&content, id).filter(|(r, _)| closed(r)) {
            let owner = crate::agent_sheet::lane_at(&row, lane, sheet.parent().unwrap_or(&sheet));
            door(p, name, owner, &row, &brief, "reopened")?;
        }
        if let Some((new, _)) =
            md::edit_first_in_section(&content, sheet::TASKS, closed, |l| Some(unclose_now(l)))
        {
            write_sheet(&sheet, &new)?;
            let row = new
                .lines()
                .find(|l| md::row_id(l).as_deref() == Some(id))
                .unwrap_or_default();
            done("reopened", row, &sheet);
            settle_parent_or_warn(p, log, name, row);
            return Ok(0);
        }
        // A row rolled off its sheet is in an agent note, under its lane's section.
        if let Some((note, kept, block)) = archived(p, name, lane, &closed)? {
            // The board first: a failure between the two writes leaves the row in both, never
            // neither. Untidied, since a tidy would archive into the note `kept` was cut from;
            // the sheet is tidied once the note is written.
            let reopened = md::insert_under_heading(&content, sheet::TASKS, &block);
            md::write_atomic(&sheet, &reopened)?;
            md::write_atomic(&note, &kept)?;
            write_sheet(&sheet, &reopened)?;
            done("reopened from the archive", &block[0], &note);
            settle_parent_or_warn(p, log, name, &block[0]);
            return Ok(0);
        }
    }
    if sheets == 0 {
        bail!("'{name}' has no task sheet yet");
    }
    eprintln!(
        "no closed task with id {id} in {name}, on its sheet, its agent board or their archives"
    );
    Ok(1)
}

/// The first closed row `closed` matches in an agent note of `name`, under `lane`'s archive
/// section: the note, its text without the row, and the row reopened with its detail lines,
/// owned by `lane` on a one-sheet project ([`crate::agent_sheet::stamp_lane`]): an agent row
/// archived before the merge carries no `#owner/` tag, so it reopened onto the human lane, where
/// fleet-triage's read of the agent lane missed it and every pass failed its add (ar-10266).
/// Err when the board's [`door`] refuses the reopened row.
fn archived(
    p: &Profile,
    name: &str,
    lane: Lane,
    closed: &dyn Fn(&str) -> bool,
) -> Result<Option<(PathBuf, String, Vec<String>)>> {
    let dir = projects::project_dir(p, name)?;
    for (_, note) in projects::version_notes(&projects::agent_dir(&dir).join("versions")) {
        let text = fs::read_to_string(&note)?;
        if let Some((kept, row, detail)) =
            md::cut_first_block_in_section(&text, archive_section(lane), closed)
        {
            let block = crate::agent_sheet::stamp_lane(
                [vec![unclose_now(&row)], detail].concat(),
                lane,
                &dir,
            );
            let lines: Vec<&str> = block.iter().map(String::as_str).collect();
            door(
                p,
                name,
                lane,
                &block[0],
                &md::brief_details(&lines, 0),
                "reopened",
            )?;
            return Ok(Some((note, kept, block)));
        }
    }
    Ok(None)
}

/// A reopened `row` whose `#of/` parent closed while it was closed would sit open under a closed
/// row, which no step moves (the orphan_request_rows KPI): ar-6522, ucp-3293 reopened under
/// ucp-196, dropped as split in the meantime. It moves under the nearest open row above that
/// parent, or loses the tag when none is open. Another project's parent is judged in that
/// project's tree ([`crate::epics::Parents`]); one no project holds is left as written.
/// [`settle_parent`] after a reopen already written: a failure only warns, since the reopen held.
pub(super) fn settle_parent_or_warn(p: &Profile, log: &Logger, name: &str, row: &str) {
    if let Err(e) = settle_parent(p, log, name, row) {
        eprintln!("warning: reopened, but its #of/ parent was not settled: {e:#}");
    }
}

pub(super) fn settle_parent(p: &Profile, log: &Logger, name: &str, row: &str) -> Result<()> {
    let (Some(id), Some(parent)) = (md::row_id(row), crate::epics::parent_of(row)) else {
        return Ok(());
    };
    let dir = projects::project_dir(p, name)?;
    let Some(moved) = relink(p, &dir, &parent) else {
        return Ok(());
    };
    let why = format!("{} (reopened {id})", moved.why());
    let hit = |l: &str| md::row_id(l).as_deref() == Some(id.as_str());
    rewrite_rows(p, log, name, "tagged", &why, hit, |l| moved.apply(l))?;
    println!("  {why}");
    Ok(())
}

/// `line` open again: `[ ]`, and the marker without what a close stamped, plus `stamp` (the
/// reopen's [`reopened_token`], in place of an earlier one). `done` puts its `done:<day>` token
/// first and the proof after it, `drop` its `dropped:` or `dup:`; each only appends, so the close is
/// that token and everything after it. The tokens before it (the id) stay, and so does any text
/// after the marker; a title that quotes one is never read, since only the last marker is. Total:
/// a row is never lost, since `edit_first_in_section` deletes on None.
pub(super) fn unclose(line: &str, stamp: &str) -> String {
    let t = line.trim_end();
    let marker = t
        .rfind("<!--")
        .and_then(|at| Some((at, at + t[at..].find("-->")?)));
    let Some((at, end)) = marker else {
        return format!("{} <!-- {stamp} -->", md::set_checkbox(t, ' '));
    };
    let inner: Vec<&str> = t[at + 4..end].split_whitespace().collect();
    let cut = inner
        .iter()
        .position(|k| {
            ["done:", "dropped:", "dup:"]
                .iter()
                .any(|c| k.starts_with(c))
        })
        .unwrap_or(inner.len());
    let head = md::set_checkbox(t[..at].trim_end(), ' ');
    let tail = &t[end + 3..];
    let mut keep: Vec<&str> = inner[..cut]
        .iter()
        .copied()
        .filter(|k| !k.starts_with("reopened:"))
        .collect();
    keep.push(stamp);
    format!("{head} <!-- {} -->{tail}", keep.join(" "))
}

/// [`unclose`] stamped with this second.
fn unclose_now(line: &str) -> String {
    unclose(line, &reopened_token(chrono::Utc::now()))
}

/// The marker token a reopen stamps: when, to the UTC second. The row carries it in the shared
/// store, so a host that did not reopen it can tell a reopen from a close a landing lost: the
/// `reopened` event is only in the record of the host that wrote it (fleet-bench merged_open_rows,
/// ar-6521: the workstation reopened ar-4272, and razer-laptop's count read a lost close).
pub(crate) fn reopened_token(at: chrono::DateTime<chrono::Utc>) -> String {
    format!("reopened:{}", at.format("%Y-%m-%dT%H:%M:%SZ"))
}

/// The marker token `done` stamps beside the proof: the day the row closed, what a project's
/// pace counts (`notes projects --stats --json`). Before the proof, so a prose proof stays last.
pub(crate) fn done_token(day: chrono::NaiveDate) -> String {
    format!("done:{}", day.format("%Y-%m-%d"))
}

/// The day a closed row closed, from its `done:` marker token.
pub(crate) fn done_on(line: &str) -> Option<chrono::NaiveDate> {
    md::marker_token(line, "done:")
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

/// `notes ptask <name> tag <query> [--add T]... [--remove T]...` - add or take hashtags off the
/// first matching open task, before its marker. A version tag is refused: `move`, `promote`
/// and `demote` own a row's release. An added `#of/` naming a closed row goes under the open row
/// above it, or is not added ([`relink`]).
#[allow(clippy::too_many_arguments)]
pub fn tag(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    add: &[String],
    remove: &[String],
    lane: Lane,
    writer: &Writer,
) -> Result<i32> {
    let add: Vec<String> = add.iter().map(|t| tag_token(t)).collect::<Result<_>>()?;
    let remove: Vec<String> = remove
        .iter()
        .map(|t| untag_token(t))
        .collect::<Result<_>>()?;
    if add.is_empty() && remove.is_empty() {
        bail!("tag needs --add <tag> or --remove <tag>");
    }
    let dir = projects::project_dir(p, name)?;
    let mut moves = Vec::new();
    let add: Vec<String> = add
        .into_iter()
        .filter(
            |t| match t.strip_prefix("#of/").and_then(|q| relink(p, &dir, q)) {
                Some(m) => {
                    moves.push(m);
                    false
                }
                None => true,
            },
        )
        .collect();
    let say = || moves.iter().for_each(|m| eprintln!("  {}", m.why()));
    if add.is_empty() && remove.is_empty() && moves.iter().all(|m| m.onto.is_none()) {
        say();
        eprintln!("nothing tagged: no open row is above the closed parent");
        return Ok(1);
    }
    let row = |l: &str| relinked(&retag(l, &add, &remove), &moves);
    refuse_rewrite(p, name, pick, lane, writer, row)?;
    let change = add
        .iter()
        .map(|t| format!("+{t}"))
        .chain(
            moves
                .iter()
                .filter_map(|m| Some(format!("+#of/{}", m.onto.as_ref()?))),
        )
        .chain(remove.iter().map(|t| format!("-{t}")))
        .collect::<Vec<_>>()
        .join(" ");
    let rc = edit(p, log, name, pick, "tagged", Some(&change), lane, |l| {
        Some(row(l))
    })?
    .0;
    say();
    Ok(rc)
}

/// `line` moved under each move's open row, or unlinked when none is open, and off the closed
/// parent should it carry that link already, unless the open row is `line` itself: a row tagged
/// under its own closed child would name itself. Why: tagging a row with the closed parent it
/// already named kept both links (ar-6522).
fn relinked(line: &str, moves: &[crate::epics::Relink]) -> String {
    moves.iter().fold(line.to_string(), |l, m| match &m.onto {
        Some(q) if md::row_id(&l).as_deref() == Some(q.as_str()) => l,
        _ => m.apply(&l),
    })
}

/// `t` as a `#tag` to take off a row: any `#owner/` word, so the one `notes doctor --projects`
/// names (`#owner/bob`) can come off with `tag --remove`; everything else as [`tag_token`].
pub(crate) fn untag_token(t: &str) -> Result<String> {
    let w = t.trim().trim_start_matches('#');
    let owner = crate::agent_sheet::OWNER;
    if w.len() > owner.len()
        && w[..owner.len()].eq_ignore_ascii_case(owner)
        && !w.contains(char::is_whitespace)
    {
        return Ok(format!("#{w}"));
    }
    tag_token(t)
}

/// `t` as the `#tag` a row carries, or why it is not one. A release tag is refused: moving a
/// row between versions is `move`, which also clears what is only legal in the open version.
pub(crate) fn tag_token(t: &str) -> Result<String> {
    let t = t.trim().trim_start_matches('#');
    if t.is_empty() || t.contains(char::is_whitespace) {
        bail!("not a tag: '{t}' (want one word, like size/s or requested)");
    }
    if md::is_version_tag(t) {
        bail!("#{t} is a release: use move, promote or demote");
    }
    let owner = crate::agent_sheet::OWNER;
    if let Some(who) = t
        .get(..owner.len())
        .filter(|n| n.eq_ignore_ascii_case(owner))
    {
        let Some(lane) = Lane::parse(&t[who.len()..]) else {
            bail!("#{t} names no owner: #{owner}human or #{owner}agent");
        };
        return Ok(lane.owner_tag());
    }
    if let Some(n) = t.strip_prefix("pts/") {
        // Digits only, written back canonical: `+5` and `05` would parse but never match `#pts/5`.
        let pts = Some(n)
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|&p| crate::epics::band(p).is_some());
        let Some(pts) = pts else {
            let scale: Vec<String> = crate::epics::POINTS
                .iter()
                .map(|(n, _)| n.to_string())
                .collect();
            bail!("#{t} is off the points scale: one of {}", scale.join(", "));
        };
        return Ok(format!("#pts/{pts}"));
    }
    Ok(format!("#{t}"))
}

/// `line` with `remove` dropped and `add` added. A row has one size and one priority, so
/// adding a `#size/<s>` or a `#urgent`/`#high`/`#normal`/`#low` replaces the one it had. It has one
/// estimate too: adding a `#pts/<n>` replaces its old points and sets its `#size/` to the
/// band they fall in ([`crate::epics::POINTS`]), over any `#size/` added beside them; adding a
/// bare `#size/<s>` drops the points, which no longer hold. So the two never disagree. It has one
/// created stamp too, its origin day, so an added `#cMMDD` lands only on a row with none:
/// `--add c1105` on a `#c1104` row gave nc-71 both (nc-83).
pub(crate) fn retag(line: &str, add: &[String], remove: &[String]) -> String {
    let stamped = md::split_created(line).1.is_some();
    let band = add.iter().find_map(|t| {
        t.strip_prefix("#pts/")
            .and_then(|n| n.parse().ok())
            .and_then(crate::epics::band)
    });
    let banded = band.map(|b| format!("#size/{b}"));
    let add: Vec<&String> = add
        .iter()
        .filter(|t| !(stamped && md::is_created_tag(&t[1..].to_lowercase())))
        .filter(|t| banded.is_none() || !t.starts_with("#size/"))
        .chain(banded.as_ref())
        .collect();
    let sized = add.iter().any(|t| t.starts_with("#size/"));
    let old = size_tag(line).filter(|t| sized && !add.iter().any(|a| *a == t));
    // A new size, banded from new points or set bare, retires every points tag the row had.
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    let old_pts: Vec<String> = head
        .split_whitespace()
        .filter(|w| sized && w.starts_with("#pts/") && !add.iter().any(|a| a == w))
        .map(str::to_string)
        .collect();
    // A row has one reason and one owner: a new `#why/` or `#owner/` replaces the one it had.
    let replaced = |prefix: &str| -> Vec<String> {
        if !add.iter().any(|t| t.starts_with(prefix)) {
            return Vec::new();
        }
        head.split_whitespace()
            .map(|w| w.trim_end_matches(','))
            .filter(|w| w.to_lowercase().starts_with(prefix) && !add.iter().any(|a| a == w))
            .map(str::to_string)
            .collect()
    };
    let owner_prefix = format!("#{}", crate::agent_sheet::OWNER);
    let old_why = replaced("#why/");
    let old_owner = replaced(&owner_prefix);
    let mut l = old
        .into_iter()
        .map(str::to_string)
        .chain(old_pts)
        .chain(old_why)
        .chain(old_owner)
        .chain(remove.iter().cloned())
        .fold(line.to_string(), |l, t| md::drop_tag(&l, &t));
    if add.iter().any(|a| md::is_priority(a)) {
        l = md::strip_priority_tag(&l);
    }
    add.iter().fold(l, |l, t| md::add_tag(&l, t))
}

/// Is `tag` (`#high`, or bare `high`) one of the priority levels?
/// The row's `#size/<s>` tag, read from its text before the marker comment.
pub(crate) fn size_tag(line: &str) -> Option<&str> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    head.split_whitespace().find(|w| w.starts_with("#size/"))
}

/// The row's `#pts/<n>` tag, read from its text before the marker comment.
pub(crate) fn points_tag(line: &str) -> Option<&str> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    head.split_whitespace().find(|w| w.starts_with("#pts/"))
}

/// The marker text a `done` will stamp, or the error explaining that it needs one.
///
/// The gate itself, kept out of `done` so it is testable without a vault. A bare `done`
/// must FAIL: the roll gate above only means something if a ticked checkbox does.
pub(crate) fn proof_stamp(proof: Option<&str>, unverified: Option<&str>) -> Result<String> {
    match (proof, unverified) {
        (Some(_), Some(_)) => bail!("--proof and --unverified are alternatives; pick one"),
        (Some(r), None) if !r.trim().is_empty() => Ok(r.trim().to_string()),
        (None, Some(w)) if !w.trim().is_empty() => Ok(format!("unverified: {}", w.trim())),
        _ => bail!(
            "done needs proof. one of:\n  \
             --proof pr:1142          a merged PR, a run id, a URL - something checkable\n  \
             --unverified \"<why>\"     no checkable artifact, and this says so out loud"
        ),
    }
}

/// `notes ptask <name> drop --why "<why>" | --dup <id> <query>` - close the first matching open
/// task undelivered. The row stays, ticked, with `dropped: <why>` or `dup:<id>` in its
/// marker, so its id is never reused, its detail lines stay under it, and the sweep and roll
/// treat it as any closed row. There is no delete.
#[allow(clippy::too_many_arguments)]
pub fn drop(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    why: Option<&str>,
    dup: Option<&str>,
    lane: Lane,
    children: Option<&Children>,
) -> Result<i32> {
    let stamp = crate::board::id_rows::drop_stamp(p, why, dup)?;
    // Read before any write, so the report cannot fail once the row is closed.
    let waiters = match (dup, sheet_and_content(p, name, lane)?) {
        (None, Some((_, content))) => {
            match find_open(&content, pick).and_then(|r| md::row_id(&r)) {
                Some(id) => waiter_notes(name, &id, &live_rows_with_lane(p, name)?),
                None => Vec::new(),
            }
        }
        _ => Vec::new(),
    };
    // A dup's children carry on under the row it duplicates, unless --children says otherwise.
    let onto_id = dup.map(|d| d.trim().to_lowercase());
    let onto = onto_id.clone().map(Children::Onto);
    let close = |l: &str| md::add_marker(&closed(l), &stamp);
    let check = |_: &str| Ok(());
    let how = children.or(onto.as_ref());
    settle_children(
        p,
        log,
        name,
        pick,
        lane,
        how,
        ("dropped", &stamp, &close, &check),
        true,
    )?;
    let (code, matched) = edit(p, log, name, pick, "dropped", Some(&stamp), lane, |l| {
        Some(close(l))
    })?;
    if matched.is_some() {
        for w in &waiters {
            eprintln!("{w}");
        }
    }
    let day = chrono::Local::now().date_naive();
    close_spent_parents(
        p,
        log,
        name,
        matched.as_deref().and_then(crate::epics::parent_of),
        day,
        onto_id.as_deref(),
    )?;
    Ok(code)
}
