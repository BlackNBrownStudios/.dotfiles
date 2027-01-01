//! The one ready check at the door of an agent board (plan mighty-dawn P2, ar-7752). The QUEUE.md
//! "Board contract" says what may sit on an agent board; a row waiting there for dispatch is ready:
//! typed, with a brief (notes-cli docs/board.md, "The brief"), sized S or M when sized, and no `#plan`. Every writer
//! that puts a row on an agent board asks [`unready`] first: `ptask add` and an outbox line filed
//! while triage is off ([`intake::file`], which sends the row to the project's `## Inbox`),
//! triage's `ptask file` (the line stays in the Inbox), and the verbs that move a filed row onto a
//! board, `reopen`, `lane agent` and `move --project` ([`door`], the row stays where it
//! is). The queue's return and hand-back paths write through those verbs. A row a live queue item
//! works is in the contract's queued or running state, so it passes.

use super::*;

/// Why a row that [`projects::needs_brief`] counts may not wait on an agent board.
const NO_BRIEF: &str =
    "no brief (a `goal:` and a `check:` detail line, notes-cli docs/board.md, \"The brief\")";

/// The size bands too large to wait on the board ([`projects::size_name`]): a row this large is split into rows sized S or M first.
const SPLIT_SIZES: [&str; 2] = ["l", "xl"];

/// `line`, with its own detail lines `details`, is a row dispatch never picks: an epic, or the
/// story row of the queue item its `item:` detail names.
pub(super) fn is_epic_or_story(line: &str, details: &[String]) -> bool {
    crate::epics::is_epic(line) || projects::is_story(details)
}

/// The open rows of a stamped `block`, as a writer is about to write it, each with its own detail
/// lines.
pub(super) fn open_rows(block: &[String]) -> Vec<(String, Vec<String>)> {
    let text = block.join("\n");
    let lines: Vec<&str> = text.lines().collect();
    let open = |&(_, l): &(usize, &&str)| md::is_open_task(l);
    let row = |(i, l): (usize, &&str)| (l.trim().to_string(), md::brief_details(&lines, i));
    lines.iter().enumerate().filter(open).map(row).collect()
}

/// Why `line`, with its own detail lines `details`, may not wait on an agent board: one reason per
/// rule it fails, empty when it is ready. A story row is owned by its item, so it is ready whatever
/// it says. An epic is held to its own rules instead ([`refuse_epic_on_board`], a session's epic
/// goes to the human sheet).
pub(super) fn unready(line: &str, details: &[String]) -> Vec<String> {
    if is_epic_or_story(line, details) {
        return Vec::new();
    }
    let mut why = Vec::new();
    if crate::md::row_type_area(line).is_none() {
        why.push("not `type(area): title`".to_string());
    }
    if projects::needs_brief(line, details) {
        why.push(NO_BRIEF.to_string());
    }
    if let Some(s) = projects::size_name(line).filter(|s| SPLIT_SIZES.contains(&s.as_str())) {
        why.push(format!("#size/{s}: split it into rows sized S or M"));
    }
    if md::find_hashtags(line).iter().any(|t| t == "plan") {
        why.push("#plan: it is planned before it reaches the board".to_string());
    }
    why
}

/// For a `block` of stamped rows (with their detail lines, as a writer is about to write them) on
/// `lane`: the first open row that may not wait on the agent board, with why as one clause. None
/// on the human lane, which takes any row.
pub(super) fn unready_block(lane: Lane, block: &[String]) -> Option<(String, String)> {
    if lane != Lane::Agent {
        return None;
    }
    open_rows(block).into_iter().find_map(|(row, details)| {
        let why = unready(&row, &details);
        (!why.is_empty()).then(|| (row, why.join("; ")))
    })
}

/// The first row of `content` that `hits`, as an edit just rewrote it, when it is an open row the
/// agent owns ([`crate::agent_sheet::owner`]), and its brief.
pub(super) fn edited_agent_row(
    content: &str,
    hits: impl Fn(&str) -> bool,
) -> Option<(String, Vec<String>)> {
    let lines: Vec<&str> = content.lines().collect();
    let from = sheet::section_of(content, &hits);
    let i = md::section_span(&lines, from)?.find(|&i| hits(lines[i]))?;
    let l = lines[i].trim_start();
    (md::is_open_task(l) && crate::agent_sheet::owner(l) == Lane::Agent)
        .then(|| (l.to_string(), md::brief_details(&lines, i)))
}

/// The row an `edit --brief` just rewrote ([`edited_agent_row`]) when its new brief leaves it
/// unbriefed ([`projects::needs_brief`]): its text and why, so the edit writes nothing (ar-9989).
/// The brief alone is checked, as the doctor's `no brief` count does: a row already on the board
/// is not refused for its size or tags.
pub(super) fn left_unbriefed(
    content: &str,
    hits: impl Fn(&str) -> bool,
) -> Option<(String, &'static str)> {
    let (row, details) = edited_agent_row(content, hits)?;
    projects::needs_brief(&row, &details).then(|| (md::task_text(&row), NO_BRIEF))
}

/// The row with id `id` in `content`'s `## Tasks` (open or closed), else in `## Waiting`, and
/// its own detail lines.
pub(super) fn row_with_brief(content: &str, id: &str) -> Option<(String, Vec<String>)> {
    let lines: Vec<&str> = content.lines().collect();
    let spans = sheet::LIVE.map(|h| md::section_span(&lines, h));
    spans.into_iter().flatten().flatten().find_map(|i| {
        let l = lines[i];
        (l.trim_start().starts_with("- [") && md::row_id(l).as_deref() == Some(id))
            .then(|| (l.trim().to_string(), md::brief_details(&lines, i)))
    })
}

/// The detail lines of `row` (found by its id, [`row_with_brief`]); none when it has no id.
pub(super) fn brief_of(content: &str, row: &str) -> Vec<String> {
    md::row_id(row)
        .and_then(|id| row_with_brief(content, &id))
        .map(|(_, d)| d)
        .unwrap_or_default()
}

/// The door for a verb (`verb` says which) that writes a filed `row`, with its `details`, onto
/// `name`'s sheet in `lane`. The human sheet takes any row here (`owner` adds [`human_door`]); the agent board refuses an epic
/// ([`refuse_epic_on_board`]) and a row that is not ready unless a live queue item works it, so
/// the verb writes nothing and the row stays where it is. Each ready refusal is a `refused` event.
pub(super) fn door(
    p: &Profile,
    name: &str,
    lane: Lane,
    row: &str,
    details: &[String],
    verb: &str,
) -> Result<()> {
    refuse_epic_on_board(lane, &[row])?;
    let why = unready(row, details);
    if lane == Lane::Human || why.is_empty() || owned(row, QUEUE_BIN) {
        return Ok(());
    }
    let why = why.join("; ");
    record_refusal(p, name, row, &why);
    bail!(
        "{}: not ready for the agent board ({why}), so it was not {verb}; {} (QUEUE.md \"Board contract\")",
        md::row_id(row).unwrap_or_else(|| row.trim().to_string()),
        remedy(name, row),
    )
}

/// The doc whose human-only table holds the keys, at its stowed path under HOME.
fn capabilities_doc() -> std::path::PathBuf {
    agent_core::session::home().join(".local/src/docs/capabilities.md")
}

/// The door of the human sheet for `owner <id> human` (capabilities.md: an action only the human
/// can do is a row there, a choice is an ask). A person moves any row; a session, queue item or
/// runner moves only one whose brief or new `details` carry a `capability: <key>` line naming a
/// key of the human-only table, so nothing lands there without the reason (plan pelsae P2). Some
/// refusal, to print before exiting `agent_core::capabilities::NO_KEY_EXIT`, when the row names no such key; an error
/// when the keys cannot be read, which is no fault of the row.
pub(super) fn human_door(writer: &Writer, row: &str, brief: &[String]) -> Result<Option<String>> {
    if !writer.automated {
        return Ok(None);
    }
    let doc = capabilities_doc();
    let keys = agent_core::capabilities::keys(&doc);
    if keys.is_empty() {
        bail!(
            "no capability key could be read from {}, so the row was not moved to the human sheet",
            doc.display()
        );
    }
    let Some(why) = unkeyed(brief, &keys) else {
        return Ok(None);
    };
    Ok(Some(format!(
        "{}: {why}, so it was not moved to the human sheet. A session moves a row there only for an act of the human-only table of {}, named on a detail line (`--detail \"capability: <key>\"`); a choice is an ask (`kblab ask add`), and anything else stays the agent's",
        md::row_id(row).unwrap_or_else(|| row.trim().to_string()),
        doc.display(),
    )))
}

/// Why `brief` gives no reason a row is the human's, or None when one of its `capability: <key>`
/// lines names a key of `keys`. The key is the first word after the colon, as agent-ask reads it.
fn unkeyed(brief: &[String], keys: &[String]) -> Option<String> {
    if keys.is_empty() {
        return Some("no capability key could be read".into());
    }
    let named: Vec<String> = brief
        .iter()
        .flat_map(|d| d.lines())
        .filter_map(|d| d.trim().strip_prefix("capability:"))
        .map(|v| {
            v.trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect()
        })
        .filter(|k: &String| !k.is_empty())
        .collect();
    if named.iter().any(|k| keys.contains(k)) {
        return None;
    }
    Some(match named.first() {
        Some(k) => format!("capability `{k}` is no key of the human-only table"),
        None => "it has no `capability: <key>` line".into(),
    })
}

/// What a refused `row` can do: an open one is given what it lacks in place; a closed one cannot
/// be edited (`edit` picks open rows), so its work is filed again.
fn remedy(name: &str, row: &str) -> String {
    if md::is_open_task(row) {
        format!("give it what it lacks (`notes ptask {name} edit <id> --brief`, a split, no #plan), or file the work through the project's Inbox")
    } else {
        "a closed row cannot be edited, so file the work again through the project's Inbox".into()
    }
}

/// One `refused` intake event for a row the ready check turned away, its why the reasons.
pub(super) fn record_refusal(p: &Profile, name: &str, line: &str, why: &str) {
    let mut ev = crate::ingest::Event::row("refused", name, "", Lane::Agent.name(), line);
    ev.why = Some(format!("not ready: {why}"));
    crate::ingest::record(p, &ev);
}

/// Whether a live queue item owns `line`: the row is started (`[/]`, the mark an item puts on its
/// row), or `<bin> overlaps <id>` names an active item that works it. A queue that cannot be asked
/// owns nothing, said on stderr, so the check still applies.
pub(super) fn owned(line: &str, bin: &str) -> bool {
    md::is_in_progress(line)
        || md::row_id(line).is_some_and(|id| {
            held(&id, bin).unwrap_or_else(|e| {
                eprintln!("could not ask {bin} whether a live item works {id}: {e}");
                false
            })
        })
}

/// Whether `<bin> overlaps <id>` names an active item (queued, running, waiting or in review) that
/// works row `id`. A host with no `bin` has no queue, so nothing holds the row there; any other
/// failure is an error, for the caller to decide which way it fails.
pub(super) fn held(id: &str, bin: &str) -> Result<bool> {
    match super::overlap::holders(bin, None, &[id.to_string()]) {
        Ok(h) => Ok(h.iter().any(|(r, _)| r == id)),
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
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
        let xs = "- [ ] fix(door): tiny #size/xs";
        assert!(unready(xs, &d(&BRIEF)).is_empty(), "xs is small enough");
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
    fn an_epic_meets_its_own_rules_not_these() {
        let row = "- [ ] epic(door): one ready check #size/l #plan <!-- id:dm-12 -->";
        assert!(unready(row, &[]).is_empty());
    }

    #[test]
    fn a_closed_row_is_told_to_file_again_not_to_edit() {
        assert!(remedy("demo", "- [ ] fix(a): b <!-- id:dm-1 -->").contains("edit <id> --brief"));
        assert!(!remedy("demo", "- [x] fix(a): b <!-- id:dm-1 -->").contains("--brief"));
    }

    #[test]
    fn a_red_triage_files_needs_no_brief() {
        let row = "- [ ] check(watch): hold-age tripped since 2026-12-02 #size/s <!-- id:dm-5 -->";
        assert!(unready(row, &[]).is_empty());
    }

    #[test]
    fn unready_block_reads_each_rows_own_brief() {
        let block = d(&[
            "- [ ] fix(a): ready #size/s <!-- id:dm-6 -->",
            "  goal: one",
            "  check: two",
            "- [ ] fix(a): bare #size/s <!-- id:dm-7 -->",
        ]);
        let (row, why) = unready_block(Lane::Agent, &block).expect("dm-7 is not ready");
        assert!(row.contains("dm-7"), "{row}");
        assert!(why.starts_with("no brief"), "{why}");
        assert!(unready_block(Lane::Agent, &block[..3]).is_none());
        assert!(unready_block(Lane::Human, &block).is_none());
    }

    /// agent-queue add --plan files a gated phase's row with one `--detail` holding its brief line
    /// and its goal: and check: lines (fleet `plan::goal_check`), and no `item:` line: the row is
    /// ready, so it waits on the board instead of the Inbox (ar-10634).
    #[test]
    fn a_gated_plan_phase_row_with_its_goal_and_check_is_ready() {
        let detail = "Phase 4 of the plan /p/plan.md: four. Read the plan whole.\ngoal: four, merged as the plan lays out\ncheck: the plan's Phases checklist ticks phase 4 with the PR that landed it, and its checks ran green";
        let mut block = d(&["- [ ] fix(a): four (P4, A plan) #after/dm-3 <!-- id:dm-4 -->"]);
        block.extend(md::detail_lines("", &d(&[detail])));
        assert!(unready_block(Lane::Agent, &block).is_none(), "{block:?}");
        // NEGATIVE CONTROL: the brief line alone, as the add filed it before, waits in the Inbox.
        let bare = d(&[&block[0], &format!("  {}", detail.lines().next().unwrap())]);
        let (_, why) = unready_block(Lane::Agent, &bare).expect("no brief");
        assert!(why.starts_with("no brief"), "{why}");
    }

    /// fleet's answer row (`ask::deliver::answer_row_words`) for an answer whose session ended:
    /// its `(ask <id>)` tag is no `ask:` marker, so it needs the goal: and check: lines it is filed
    /// with, and with them it is ready (ar-12244).
    #[test]
    fn an_answered_ask_row_with_its_brief_is_ready() {
        let row = "- [ ] chore(ask): Keep it? -> answered: keep (ask A1) #size/s #owner/agent <!-- id:dm-9 -->";
        let block = d(&[
            row,
            "  goal: the answer to ask A1 is carried out, since the session that asked it is gone",
            "  check: the work the answer decides is merged or filed as its own row, and that PR or row closes this one (agent-ask show A1 has the question and its context)",
        ]);
        assert!(unready_block(Lane::Agent, &block).is_none(), "{block:?}");
        // NEGATIVE CONTROL: the row as it was filed before, with no brief, waits in the Inbox.
        let (_, why) = unready_block(Lane::Agent, &block[..1]).expect("no brief");
        assert!(why.starts_with("no brief"), "{why}");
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

    #[test]
    fn only_a_known_capability_key_says_why_a_row_is_the_humans() {
        let keys = d(&["pay", "physical"]);
        assert_eq!(
            unkeyed(&d(&["capability: pay; the $8 charge"]), &keys),
            None
        );
        assert_eq!(
            unkeyed(&d(&["goal: g", "capability:physical"]), &keys),
            None
        );
        let none = unkeyed(&d(&["sheet: the human decides"]), &keys).unwrap();
        assert!(none.contains("no `capability: <key>` line"), "{none}");
        let unknown = unkeyed(&d(&["capability: decide"]), &keys).unwrap();
        assert!(unknown.contains("`decide` is no key"), "{unknown}");
        // An unreadable table refuses, so a missing doc never lets a keyless row through.
        assert!(unkeyed(&d(&["capability: pay"]), &[]).is_some());
    }

    #[test]
    fn the_shipped_table_has_the_keys_rows_name() {
        let doc = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/capabilities.md");
        let keys = agent_core::capabilities::keys(std::path::Path::new(doc));
        assert_eq!(unkeyed(&d(&["capability: store-credential"]), &keys), None);
    }
}
