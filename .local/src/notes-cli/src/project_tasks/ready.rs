//! The one ready check at the door of an agent board (plan mighty-dawn P2, ar-7752). The QUEUE.md
//! "Board contract" says what may sit on an agent board; a row waiting there for dispatch is ready:
//! typed, with a brief (README "The brief"), sized S or M when sized, and no `#plan`. Every writer
//! that puts a row on an agent board asks [`unready`] first: `ptask add` and an outbox line filed
//! while triage is off ([`intake::file`], which sends the row to the project's `## Inbox`),
//! triage's `ptask file` (the line stays in the Inbox), and the verbs that move a filed row onto a
//! board, `reopen`, `lane agent` and `move --project` ([`refuse_unready`], the row stays where it
//! is). The queue's return and hand-back paths write through those verbs. A row a live queue item
//! works is in the contract's queued or running state, so it passes.

use super::*;

/// The sizes a ready row may carry: anything larger is split into rows of these first.
const READY_SIZES: [&str; 2] = ["#size/s", "#size/m"];

/// Why `line`, with its own detail lines `details`, may not wait on an agent board: one reason per
/// rule it fails, empty when it is ready. A row with an `item:` detail is its queue item's story
/// row, owned by that item, so it is ready whatever it says.
pub(crate) fn unready(line: &str, details: &[String]) -> Vec<String> {
    if details.iter().any(|d| d.starts_with("item: ")) {
        return Vec::new();
    }
    let mut why = Vec::new();
    if projects::row_type_area(line).is_none() {
        why.push("not `type(area): title`".to_string());
    }
    if projects::needs_brief(line, details) {
        why.push(
            "no brief (a `goal:` and a `check:` detail line, README \"The brief\")".to_string(),
        );
    }
    if let Some(s) = size_tag(line).filter(|s| !READY_SIZES.contains(&s.to_lowercase().as_str())) {
        why.push(format!("{s}: split it into rows sized S or M"));
    }
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    if md::find_hashtags(head).iter().any(|t| t == "plan") {
        why.push("#plan: it is planned before it reaches the board".to_string());
    }
    why
}

/// The first open row of `block` (stamped rows with their detail lines, as a writer is about to
/// write them) that is not ready, with why.
pub(crate) fn unready_row(block: &[String]) -> Option<(String, Vec<String>)> {
    let text = block.join("\n");
    let lines: Vec<&str> = text.lines().collect();
    lines.iter().enumerate().find_map(|(i, l)| {
        if !md::is_open_task(l) {
            return None;
        }
        let why = unready(l.trim_start(), &md::brief_details(&lines, i));
        (!why.is_empty()).then(|| (l.trim().to_string(), why))
    })
}

/// The row with id `id` in `content`'s `## Tasks`, open or closed, and its own detail lines.
pub(super) fn row_with_brief(content: &str, id: &str) -> Option<(String, Vec<String>)> {
    let lines: Vec<&str> = content.lines().collect();
    let span = md::section_span(&lines, sheet::TASKS)?;
    span.into_iter().find_map(|i| {
        let l = lines[i];
        (l.trim_start().starts_with("- [") && md::row_id(l).as_deref() == Some(id))
            .then(|| (l.trim().to_string(), md::brief_details(&lines, i)))
    })
}

/// The detail lines of `row` (found by its id) in `content`'s `## Tasks`; none when it has no id.
pub(super) fn brief_of(content: &str, row: &str) -> Vec<String> {
    md::row_id(row)
        .and_then(|id| row_with_brief(content, &id))
        .map(|(_, d)| d)
        .unwrap_or_default()
}

/// The door for a verb that writes a filed `row`, with its `details`, onto `name`'s sheet in
/// `lane`: the agent board refuses an epic ([`refuse_epic_on_board`]) and a row that is not ready
/// ([`refuse_unready`]); the human sheet takes either.
pub(super) fn door(
    p: &Profile,
    name: &str,
    lane: Lane,
    row: &str,
    details: &[String],
    verb: &str,
) -> Result<()> {
    refuse_epic_on_board(lane, &[row])?;
    if lane == Lane::Agent {
        refuse_unready(p, name, row, details, verb)?;
    }
    Ok(())
}

/// Why a row fails the check, as one clause: the reasons joined.
pub(crate) fn reasons(why: &[String]) -> String {
    why.join("; ")
}

/// The door for a verb that moves a filed row onto the agent board of project `name` (`verb` says
/// which): Err, naming why, when the row is not ready and no live queue item works it, so the verb
/// writes nothing and the row stays where it is. Each refusal is a `refused` intake event.
pub(super) fn refuse_unready(
    p: &Profile,
    name: &str,
    line: &str,
    details: &[String],
    verb: &str,
) -> Result<()> {
    let why = unready(line, details);
    if why.is_empty() || owned(line, QUEUE_BIN) {
        return Ok(());
    }
    let why = reasons(&why);
    record_refusal(p, name, line, &why);
    bail!(
        "{}: not ready for the agent board ({why}), so it was not {verb}; give it what it lacks (`notes ptask {name} edit <id> --brief`, a split, no #plan), or file the work through the project's Inbox (QUEUE.md \"Board contract\")",
        md::row_id(line).unwrap_or_else(|| line.trim().to_string()),
    )
}

/// One `refused` intake event for a row the ready check turned away, its why the reasons.
pub(crate) fn record_refusal(p: &Profile, name: &str, line: &str, why: &str) {
    let mut ev = crate::ingest::Event::row("refused", name, "", Lane::Agent.name(), line);
    ev.why = Some(format!("not ready: {why}"));
    crate::ingest::record(p, &ev);
}

/// Whether a live queue item owns `line`: the row is started (`[/]`, the mark an item puts on its
/// row), or `<bin> overlaps <id>` names an active item that works it. A queue that cannot be asked
/// owns nothing, said on stderr, so the check still applies.
pub(super) fn owned(line: &str, bin: &str) -> bool {
    if md::is_in_progress(line) {
        return true;
    }
    let Some(id) = md::row_id(line) else {
        return false;
    };
    match super::overlap::holders(bin, None, std::slice::from_ref(&id)) {
        Ok(h) => h.iter().any(|(r, _)| *r == id),
        Err(e) => {
            eprintln!("could not ask {bin} whether a live item works {id}: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    const BRIEF: [&str; 2] = [
        "goal: the door refuses an unready row",
        "check: the bats pass",
    ];

    #[test]
    fn a_typed_briefed_small_row_is_ready() {
        let row = "- [ ] fix(door): one check #size/s <!-- id:dm-1 -->";
        assert!(unready(row, &d(&BRIEF)).is_empty());
        let no_size = "- [ ] fix(door): one check <!-- id:dm-1 -->";
        assert!(unready(no_size, &d(&BRIEF)).is_empty());
    }

    #[test]
    fn each_rule_names_its_reason() {
        let why = unready("- [ ] the door #size/l #plan <!-- id:dm-2 -->", &[]);
        assert_eq!(why.len(), 4, "{why:?}");
        assert!(why[0].contains("type(area)"));
        assert!(why[1].contains("no brief"));
        assert!(why[2].starts_with("#size/l"));
        assert!(why[3].starts_with("#plan"));
        let xl = unready("- [ ] fix(door): big #size/xl", &d(&BRIEF));
        assert_eq!(xl.len(), 1, "{xl:?}");
    }

    #[test]
    fn a_goal_without_a_check_is_no_brief() {
        let why = unready("- [ ] fix(door): half #size/m", &d(&BRIEF[..1]));
        assert_eq!(why.len(), 1, "{why:?}");
    }

    #[test]
    fn a_plan_word_in_the_marker_or_title_text_is_no_plan_tag() {
        let row = "- [ ] fix(door): the plan reader #size/m <!-- id:dm-3 plan -->";
        assert!(unready(row, &d(&BRIEF)).is_empty());
    }

    #[test]
    fn a_story_row_is_its_items_and_ready() {
        let row = "- [ ] feat(x): P2 the switch #size/l #plan <!-- id:dm-4 -->";
        assert!(unready(row, &d(&["item: some-slug"])).is_empty());
    }

    #[test]
    fn a_red_triage_files_needs_no_brief() {
        let row = "- [ ] check(watch): hold-age tripped since 2026-12-02 #size/s <!-- id:dm-5 -->";
        assert!(unready(row, &[]).is_empty());
    }

    #[test]
    fn unready_row_reads_each_rows_own_brief() {
        let block = d(&[
            "- [ ] fix(a): ready #size/s <!-- id:dm-6 -->",
            "  goal: one",
            "  check: two",
            "- [ ] fix(a): bare #size/s <!-- id:dm-7 -->",
        ]);
        let (row, why) = unready_row(&block).expect("dm-7 is not ready");
        assert!(row.contains("dm-7"), "{row}");
        assert!(why[0].contains("no brief"), "{why:?}");
        assert!(unready_row(&block[..3]).is_none());
    }

    #[test]
    fn a_started_row_is_owned_and_a_queue_that_cannot_be_asked_owns_nothing() {
        assert!(owned(
            "- [/] fix(a): b <!-- id:dm-8 -->",
            "/nonexistent/agent-queue"
        ));
        assert!(!owned(
            "- [ ] fix(a): b <!-- id:dm-8 -->",
            "/nonexistent/agent-queue"
        ));
        assert!(!owned("- [ ] fix(a): b", "/nonexistent/agent-queue"));
    }

    #[test]
    fn row_with_brief_finds_a_closed_row_and_its_details() {
        let sheet = "# demo\n\n## Tasks\n\n- [x] fix(a): b <!-- id:dm-9 done:2026-12-01 -->\n  goal: g\n  check: c\n- [ ] fix(a): other <!-- id:dm-10 -->\n";
        let (row, det) = row_with_brief(sheet, "dm-9").expect("dm-9");
        assert!(row.starts_with("- [x]"));
        assert_eq!(det, d(&["goal: g", "check: c"]));
        assert!(row_with_brief(sheet, "dm-11").is_none());
    }
}
