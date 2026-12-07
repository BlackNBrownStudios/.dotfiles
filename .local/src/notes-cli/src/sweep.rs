//! The priority-lane sweep: a `### Urgent` / `### High` / `### Normal` / `### Low` lane each, in
//! Focus a `### Parked` lane ([`md::PARKED`]), then `---` and `### Done`. Every lane header is emitted even when empty so the columns stay put as drop
//! targets, and an untagged task dropped under one inherits that lane's tag. The tag is the
//! source of truth; position decides only for a task that has none. Inside a lane the human
//! groups rows with a blank, a `---`, or a named `#### ` subsection ([`is_subsection`]).
//!
//! The daily note's `## Focus` is laid out here. A project sheet's `## Tasks` is taken apart
//! by the same bucketing ([`task_body`]) and laid out in its sections by `project_sweep`, so
//! one parser answers "which rows, with which detail lines", for both.

use crate::md;

/// Which bucket a line landed in, so an indented follow-on line can land in the same one.
#[derive(Clone, Copy)]
enum Bucket {
    Open(usize),
    Done,
}

/// The number of lanes: the index of the trailing bucket for lines that are no task.
const LANES: usize = md::PRIORITIES.len();

/// The Focus bucket for a task carrying [`md::PARKED`], whatever its priority.
// mechanism: a bucket index, one past the no-task bucket
const PARKED: usize = LANES + 1;

/// Lane index for an open task, else [`LANES`] (no priority tag).
fn lane_of(line: &str) -> usize {
    md::priority_index(line).unwrap_or(LANES)
}

/// The headings a sheet's `## Tasks` is cut into, above its `---` and `### Done`
/// (`project_sweep`), one a `project_sweep::Section` in its order. Scaffold in that layout
/// only: a daily note's `### Now` is the human's.
pub(crate) const TASK_SECTIONS: [&str; 5] = [
    "### Epics",
    "### Now",
    "### Next up",
    "### Board",
    "### Backlog",
];

/// A `###` heading or `---` rule this sweep owns, so it is re-emitted only where the sweep
/// puts it and an authored heading elsewhere survives as content. It sits at column 0, like
/// markdown.lua's `is_scaffold`: an indented `---` or `### Low` is a row's note, so only the
/// end is trimmed.
fn is_scaffold(line: &str, layout: Layout) -> bool {
    let t = line.trim_end();
    t == "---"
        || t.eq_ignore_ascii_case("### Done")
        || md::PRIORITIES
            .iter()
            .any(|(_, _, h)| t.eq_ignore_ascii_case(h))
        || (layout == Layout::Focus && t.eq_ignore_ascii_case(md::PARKED.1))
        || (layout == Layout::Tasks && TASK_SECTIONS.iter().any(|h| t.eq_ignore_ascii_case(h)))
}

/// A Focus subsection: a column-0 `#### <name>` line inside a lane. It stays in the lane it sits
/// in, at its place, and opens a group the rows after it belong to (human, 2026-11-30: "use ####
/// in between urgent etc to make subsections"). It stays when no row follows it, so a heading
/// typed before its rows survives the save. Indented, it is a row's note.
pub(crate) fn is_subsection(line: &str) -> bool {
    line.strip_prefix("####")
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_whitespace()) && !r.trim().is_empty())
}

/// A Focus group break: the blank the human leaves between rows, or their own `---` rule.
pub(crate) const RULE: &str = "---";

/// Is `lines[i]` a `---` the human put between Focus rows to group them, rather than the one
/// the sweep writes above `### Done`? It is when a row follows it: the next non-blank line is
/// no scaffold, skipping the rest of a run of rules (human, 2026-11-17: "I'd like to add '---'
/// for my own organization within focus"). It sits at column 0: an indented `---` is a row's
/// note. Like a blank, a rule with no row above it in its lane has nothing to group and goes.
pub(crate) fn is_group_rule<S: AsRef<str>>(lines: &[S], i: usize) -> bool {
    let is_rule = |l: &str| l.trim_end() == RULE;
    is_rule(lines[i].as_ref())
        && lines[i + 1..]
            .iter()
            .map(AsRef::as_ref)
            .find(|l| !l.trim().is_empty() && !is_rule(l))
            .is_some_and(|n| !n.starts_with("## ") && !is_scaffold(n, Layout::Focus))
}

/// Mark a group break: a rule outranks a blank, so `- a` / blank / `---` / `- b` keeps the rule.
pub(crate) fn mark_break(gap: &mut Option<&'static str>, b: &'static str) {
    if *gap != Some(RULE) {
        *gap = Some(b);
    }
}

/// The lane a scaffold heading opens, [`PARKED`] included. `None` for a non-lane scaffold
/// (`---`, `### Done`).
fn scaffold_lane(line: &str) -> Option<usize> {
    let t = line.trim_end();
    if t.eq_ignore_ascii_case(md::PARKED.1) {
        return Some(PARKED);
    }
    md::PRIORITIES
        .iter()
        .position(|(_, _, h)| t.eq_ignore_ascii_case(h))
}

/// Everything one list body holds, sorted into buckets. The two layouts below differ only
/// in how they EMIT this - the bucketing rule is shared so they cannot disagree about which
/// lane a task is in.
struct Buckets {
    /// One per lane, a bucket for lines that are no task ([`LANES`]: prose on a sheet, an
    /// authored heading or comment in Focus), and Focus's [`PARKED`] tasks.
    open: Vec<Vec<String>>,
    done: Vec<String>,
}

/// Rebuild one list body, grouped under a `### <Lane>` heading each, with a trailing
/// `### Done`. This is the `## Focus` layout: the lanes are the whole of it, so a note holds
/// them from the day it is made, and the headings are drop targets, so they are emitted even
/// when empty. Nothing is unlaned: an empty `- [ ]` slot goes, a line of text is a task
/// ([`md::loose_task`]), and a task with no lane takes [`md::FOCUS_DEFAULT_PRIORITY`].
fn rebuild(body: &[&str]) -> Vec<String> {
    let mut b = bucket(body, Layout::Focus, true);
    let mut out: Vec<String> = Vec::new();
    out.append(&mut b.open[LANES]);
    for (i, (_, _, heading)) in md::PRIORITIES.iter().enumerate() {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.push((*heading).to_string());
        out.extend(in_progress_last(std::mem::take(&mut b.open[i])));
    }
    out.push(String::new());
    out.push(md::PARKED.1.to_string());
    out.extend(in_progress_last(std::mem::take(&mut b.open[PARKED])));
    out.push(String::new());
    out.push("---".to_string());
    out.push("### Done".to_string());
    out.extend(b.done);
    out
}

/// One task row with the indented lines under it (wrapped text, details, child rows).
pub(crate) type Block = Vec<String>;

/// A `## Tasks` body taken apart for `project_sweep` to lay out: the prose lines, the open and
/// closed row blocks; an empty `- [ ] ` slot is dropped. Open blocks come out grouped
/// by priority and in file order within one, which a stable sort by [`crate::rank`] keeps.
pub(crate) struct TaskBody {
    pub prose: Vec<String>,
    pub open: Vec<Block>,
    pub done: Vec<Block>,
}

/// `retag` gives an untagged row the default priority; without it every row keeps its bytes.
pub(crate) fn task_body(body: &[&str], retag: bool) -> TaskBody {
    let mut b = bucket(body, Layout::Tasks, retag);
    let prose = std::mem::take(&mut b.open[LANES]);
    let open = (0..LANES)
        .flat_map(|i| blocks(std::mem::take(&mut b.open[i])))
        .collect();
    TaskBody {
        prose,
        open,
        done: blocks(b.done),
    }
}

/// Split one bucket's lines into row blocks: an indented line belongs to the row above it,
/// which `bucket` already put in the same bucket right after it.
fn blocks(lines: Vec<String>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for l in lines {
        match out.last_mut() {
            Some(b) if l.is_empty() || l.starts_with(char::is_whitespace) => b.push(l),
            _ => out.push(vec![l]),
        }
    }
    out
}

/// One Focus lane with its in-progress `[/]` rows moved below its open `[ ]` rows, each kind in
/// its own order, inside every group the human's breaks (a blank or a `---`) mark off, so a
/// group never mixes with the next. A row's indented lines move with it, whatever their own mark
/// (human, 2026-11-17: what I am already on sorts to the bottom of its lane).
fn in_progress_last(lane: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lane.len());
    let mut group: Vec<String> = Vec::new();
    let flush = |group: &mut Vec<String>, out: &mut Vec<String>| {
        let (open, started): (Vec<Block>, Vec<Block>) = blocks(std::mem::take(group))
            .into_iter()
            .partition(|b| !md::is_in_progress(&b[0]));
        out.extend(open.into_iter().chain(started).flatten());
    };
    for l in lane {
        if l.is_empty() || l == RULE {
            flush(&mut group, &mut out);
            out.push(l);
        } else if is_subsection(&l) {
            // A subsection opens a group: its rows sort below it, never across it.
            flush(&mut group, &mut out);
            group.push(l);
        } else {
            group.push(l);
        }
    }
    flush(&mut group, &mut out);
    out
}

/// Which list a body is, for the two things they answer differently: what a line of text is,
/// and the lane of a task nobody placed.
#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Focus,
    Tasks,
}

/// The bucket a line that is no task lands in: a Focus subsection ([`is_subsection`]) in the
/// lane it sits in, at its place, after the break pending there; anything else, or a subsection
/// above every lane and below no row, in the trailing bucket above the lists.
fn prose_lane(line: &str, layout: Layout, lane: Option<usize>) -> usize {
    match lane {
        Some(i) if layout == Layout::Focus && is_subsection(line) => i,
        _ => LANES,
    }
}

/// Put a top-level `row` in bucket `i`, after the group break pending there (see [`bucket`]).
/// Returns `i`, the lane the row landed in.
fn land(
    open: &mut [Vec<String>],
    pending: &mut [Option<&'static str>],
    i: usize,
    row: String,
) -> usize {
    if let Some(b) = pending[i].take() {
        if !open[i].is_empty() {
            open[i].push(b.to_string());
        }
    }
    open[i].push(row);
    i
}

/// Sort one list body into buckets. Shared by both layouts.
fn bucket(body: &[&str], layout: Layout, retag: bool) -> Buckets {
    let default = match layout {
        Layout::Focus => md::FOCUS_DEFAULT_PRIORITY,
        Layout::Tasks => md::DEFAULT_PRIORITY,
    };
    let mut open: Vec<Vec<String>> = vec![Vec::new(); PARKED + 1];
    let mut done: Vec<String> = Vec::new();
    let mut cur_lane: Option<usize> = None;
    // Where the last top-level line went, so its indented children follow it.
    let mut last: Option<Bucket> = None;
    // Group breaks (Focus only): a blank after a row marks a break in the lane it sits in (its
    // heading, else the lane of the open row above it), kept before the NEXT row that lands in
    // that lane when one is already there. So the break survives the row beside it being
    // checked off or re-tagged away, never opens a lane or goes to Done, and a blank between a
    // row and its indented note is no break (human, 2026-11-12:
    // "sometimes I need to still organize a group"). The human's own `---` between rows
    // ([`is_group_rule`]) is the same kind of break, kept as a rule.
    let mut pending: Vec<Option<&'static str>> = vec![None; PARKED + 1];
    let mut last_open: Option<usize> = None;

    for (n, l) in body.iter().enumerate() {
        let t = l.trim();
        // A sheet row's brief can hold a paragraph break: a blank with an indented line after
        // it stays in the row's block (`md::brief_end`), where any other blank goes.
        if t.is_empty() && layout == Layout::Tasks {
            let more = body[n + 1..]
                .iter()
                .find(|l| !l.trim().is_empty())
                .is_some_and(|l| l.starts_with(char::is_whitespace));
            match last {
                Some(Bucket::Open(i)) if more && i < LANES => open[i].push(String::new()),
                Some(Bucket::Done) if more => done.push(String::new()),
                _ => {}
            }
            continue;
        }
        let rule = layout == Layout::Focus && is_group_rule(body, n);
        if (t.is_empty() || rule) && layout == Layout::Focus {
            if let Some(i) = last_open.map(|o| cur_lane.unwrap_or(o)) {
                mark_break(&mut pending[i], if rule { RULE } else { "" });
            }
            continue;
        }
        if is_scaffold(l, layout) {
            cur_lane = scaffold_lane(l);
            last = None;
            last_open = None;
            pending.fill(None);
            continue;
        }
        // An indented line belongs to the task above it: a wrapped continuation, or a
        // subtask. Bucketing it on its own would tear it off its parent and float it to the
        // top of the list.
        if !t.is_empty() && l.starts_with(char::is_whitespace) {
            if let Some(b) = last {
                pending.fill(None);
                match b {
                    Bucket::Open(i) => open[i].push((*l).to_string()),
                    Bucket::Done => done.push((*l).to_string()),
                }
                continue;
            }
        }
        // Past the indent check, so a note under a task stays a note. What is left and indented
        // has no task above it, which makes it a line of its own.
        let task = if layout == Layout::Focus {
            md::loose_task(l)
        } else {
            None
        };
        let l = task.as_deref().unwrap_or(l);
        if md::is_checked(l) {
            done.push(l.to_string());
            last = Some(Bucket::Done);
        } else if md::is_empty_unchecked(l) {
            last = None;
        } else if md::is_task(l) {
            // A parked Focus task sits in Parked whatever its priority, which it keeps.
            let parked = layout == Layout::Focus && md::is_parked(l);
            let (i, row) = match md::task_priority(l) {
                _ if parked => (PARKED, l.to_string()),
                Some(_) => (lane_of(l), l.to_string()), // the tag is the source of truth
                None => {
                    // Untagged: inherit the lane it was dropped under (`### Parked` gives
                    // `#parked`), else take the default. A Focus task leaves here TAGGED - an open task with no stated
                    // priority used to sort above `### Urgent`. A sheet row with no lane over
                    // it stays untagged: it is untriaged, and a default `#high` would hide that
                    // (human, 2026-11-09: every row gets a real priority from triage).
                    let i = cur_lane.unwrap_or(default);
                    // Never an epic: it ranks as its most urgent open row, not by a tag.
                    let tag = retag
                        && (layout == Layout::Focus || cur_lane.is_some())
                        && !crate::epics::is_epic(l);
                    let row = if tag {
                        let tag = if i == PARKED {
                            md::PARKED.0
                        } else {
                            md::PRIORITIES[i].1
                        };
                        md::add_tag(l, tag)
                    } else {
                        l.to_string()
                    };
                    (i, row)
                }
            };
            last_open = Some(land(&mut open, &mut pending, i, row));
            last = Some(Bucket::Open(i));
        } else if !t.is_empty() {
            let i = prose_lane(l, layout, cur_lane.or(last_open));
            last_open = Some(land(&mut open, &mut pending, i, l.to_string()));
            last = Some(Bucket::Open(i));
        }
    }
    Buckets { open, done }
}

/// Sweep the one `## <heading>` section `pred` accepts, leaving the rest of `content` alone.
/// `None` when the section is absent or already organized.
///
/// The section ends at the next H2 OR at [`md::ROLLUP_START`]: the mirrored block after that
/// sentinel is generated, not authored, so it is left in place.
pub(crate) fn sweep_section(content: &str, pred: impl Fn(&str) -> bool) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.iter().position(|l| {
        l.strip_prefix("## ")
            .map(|r| pred(r.trim()))
            .unwrap_or(false)
    })?;
    let end = md::section_end(&lines, start + 1);
    let mut body: Vec<&str> = lines[start + 1..end].to_vec();
    while body.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        body.pop();
    }
    let rebuilt = rebuild(&body);

    let mut out: Vec<String> = lines[..=start].iter().map(|s| s.to_string()).collect();
    out.extend(rebuilt);
    out.push(String::new()); // one blank before the next section / rollup block
    out.extend(lines[end..].iter().map(|s| s.to_string()));

    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    (joined != content).then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn focus(body: &str) -> String {
        sweep_section(body, |h| h.eq_ignore_ascii_case("Focus")).unwrap()
    }

    // A #parked row files under `### Parked` whatever its priority, which it keeps; a row typed
    // there with no tag takes #parked; one whose #parked was removed goes back to its lane; a
    // parked row checked off goes to Done. tests/integ/notes_save_sweep.bats runs the same input
    // through markdown.lua.
    #[test]
    fn golden_parked_rows_file_under_parked() {
        let note = "## Focus\n### Urgent\n- [ ] call bob #urgent #parked\n    after the launch\n- [ ] fire #urgent\n### Parked\n- [ ] typed here\n- [ ] unparked #high\n- [x] closed #parked #low\n\n## Notes\n";
        let expected = "## Focus\n### Urgent\n- [ ] fire #urgent\n\n### High\n- [ ] unparked #high\n\n### Normal\n\n### Low\n\n### Parked\n- [ ] call bob #urgent #parked\n    after the launch\n- [ ] typed here #parked\n\n---\n### Done\n- [x] closed #parked #low\n\n## Notes\n";
        let out = focus(note);
        assert_eq!(out, expected);
        assert!(
            sweep_section(&out, |h| h == "Focus").is_none(),
            "idempotent"
        );
    }

    // `### Parked` is Focus scaffold only: on a project sheet it is the human's text and a
    // #parked row keeps its priority section.
    #[test]
    fn a_sheet_has_no_parked_lane() {
        let t = task_body(&["### Parked", "- [ ] a #parked #high"], true);
        assert_eq!(t.prose, vec!["### Parked"]);
        assert_eq!(t.open, vec![vec!["- [ ] a #parked #high"]]);
    }

    // A sheet row's brief can hold an indented `---` or `### Now`: a note of the row, not the
    // scaffold that closes a section. Only the same text at column 0 is scaffold.
    #[test]
    fn a_sheet_rows_indented_scaffold_stays_in_its_block() {
        let body = [
            "- [ ] a #low",
            "    ---",
            "    ### Now",
            "### Now",
            "- [ ] b #low",
        ];
        let t = task_body(&body, true);
        assert_eq!(
            t.open,
            vec![
                vec!["- [ ] a #low", "    ---", "    ### Now"],
                vec!["- [ ] b #low"]
            ]
        );
        assert!(t.prose.is_empty(), "{:?}", t.prose);
    }

    // A tag written past the trailing marker is invisible to `task_text`, which truncates at
    // the first `<!--` before stripping tags. It would then leak as raw `#urgent` onto every
    // board row and cockpit line. Every closed row on a project sheet carries a `pr:` marker.
    #[test]
    fn an_inherited_tag_lands_before_the_trailing_marker() {
        let out = focus("## Focus\n### Urgent\n- [ ] dropped <!-- pr:307 -->\n\n## Notes\n");
        assert!(
            out.contains("- [ ] dropped #urgent <!-- pr:307 -->"),
            "tag belongs before the marker:\n{out}"
        );
        assert!(
            !out.contains("--> #urgent"),
            "never past the marker:\n{out}"
        );
        // and the display path agrees: no tag survives into the rendered text
        assert_eq!(
            md::task_text("- [ ] dropped #urgent <!-- pr:307 -->"),
            "dropped"
        );
    }

    // Re-tagging an already-tagged line would double it on every sweep.
    #[test]
    fn add_tag_is_idempotent_through_a_re_sweep() {
        let once = focus("## Focus\n### Urgent\n- [ ] dropped <!-- pr:307 -->\n\n## Notes\n");
        assert!(
            sweep_section(&once, |h| h.eq_ignore_ascii_case("Focus")).is_none(),
            "a second sweep of swept content is a no-op:\n{once}"
        );
    }

    // An indented line belongs to the task above it. Bucketing it alone tore a wrapped
    // continuation off its parent and floated it to the top of the list.
    #[test]
    fn a_wrapped_continuation_stays_with_its_task() {
        let out = focus(
            "## Focus\n- [ ] plain\n- [ ] outlook integration #high\n      needs OAuth2 first\n\n## Notes\n",
        );
        assert!(
            out.contains("- [ ] outlook integration #high\n      needs OAuth2 first"),
            "continuation stays attached:\n{out}"
        );
        let high = out.find("### High").unwrap();
        assert!(
            out.find("needs OAuth2").unwrap() > high,
            "and inside the lane:\n{out}"
        );
    }

    // Same rule for a nested subtask, which `is_task` would otherwise bucket on its own.
    #[test]
    fn a_nested_subtask_stays_under_its_parent() {
        let out = focus(
            "## Focus\n- [ ] parent #urgent\n    - [ ] child\n    - [x] done child\n\n## Notes\n",
        );
        assert!(
            out.contains("- [ ] parent #urgent\n    - [ ] child\n    - [x] done child"),
            "the block stays contiguous:\n{out}"
        );
        // the done CHILD is not promoted into the Done list away from its parent
        let done = out.find("### Done").unwrap();
        assert!(
            out.find("done child").unwrap() < done,
            "child stays put:\n{out}"
        );
    }

    // A blank after a row is a group break the human made, kept in its lane before the next
    // row that lands there: it survives the row above it being checked off (b) or the row below
    // it re-tagged away (c), a run collapses to one, none opens a lane (u) or goes to Done, a
    // blank before an indented note is no break, and a re-sweep changes nothing.
    // tests/integ/notes_save_sweep.bats ("a save keeps the blank lines that group a lane")
    // runs the same input through markdown.lua.
    #[test]
    fn golden_blank_lines_group_rows_inside_a_lane() {
        let note = "## Focus\n### High\n- [ ] h1 #high\n### Low\n- [ ] a #low\n- [x] b #low\n\n- [ ] c #urgent\n- [ ] d #low\n\n    its note\n- [ ] e #low\n\n\n- [ ] f #low\n### Urgent\n\n- [ ] u #urgent\n\n- [x] g\n\n- [x] h\n\n## Notes\n";
        let expected = "## Focus\n### Urgent\n- [ ] c #urgent\n- [ ] u #urgent\n\n### High\n- [ ] h1 #high\n\n### Normal\n\n### Low\n- [ ] a #low\n\n- [ ] d #low\n    its note\n- [ ] e #low\n\n- [ ] f #low\n\n### Parked\n\n---\n### Done\n- [x] b #low\n- [x] g\n- [x] h\n\n## Notes\n";
        let out = focus(note);
        assert_eq!(out, expected);
        assert!(sweep_section(&out, |h| h.eq_ignore_ascii_case("Focus")).is_none());
    }

    // The human's own `---` between rows is a group break kept as a rule, in its lane, before
    // the next row that lands there; blanks padding it collapse into it; one above a heading,
    // or the sweep's own above `### Done`, is scaffold and re-emitted only there; a re-sweep
    // changes nothing. tests/integ/notes_save_sweep.bats ("a save keeps the rules that group a
    // lane") runs the same input through markdown.lua.
    #[test]
    fn golden_rules_group_rows_inside_a_lane() {
        let note = "## Focus\n### Low\n- [ ] a #low\n---\n\n---\n- [ ] b #low\n\n---\n\n- [ ] c #low\n---\n- [x] d #low\n---\n- [ ] e #low\n---\n### High\n- [ ] h #high\n\n---\n### Done\n\n## Notes\n";
        let expected = "## Focus\n### Urgent\n\n### High\n- [ ] h #high\n\n### Normal\n\n### Low\n- [ ] a #low\n---\n- [ ] b #low\n---\n- [ ] c #low\n---\n- [ ] e #low\n\n### Parked\n\n---\n### Done\n- [x] d #low\n\n## Notes\n";
        let out = focus(note);
        assert_eq!(out, expected);
        assert!(sweep_section(&out, |h| h.eq_ignore_ascii_case("Focus")).is_none());
    }

    // A `####` subsection stays in its lane at its place, with the rows under it: an untagged
    // row inherits the lane, a `[/]` row sorts to the bottom of its subsection and never across
    // the next heading, a row tagged for another lane leaves, a heading with no rows stays, and
    // one above every lane stays above them; a re-sweep changes nothing.
    // tests/integ/notes_save_sweep.bats ("a save keeps a #### subsection in its lane") runs the
    // same input through markdown.lua.
    #[test]
    fn golden_subsections_stay_in_their_lane() {
        let note = "## Focus\n#### loose\n### High\n- [ ] h0 #high\n#### A\n- [/] a1 #high\n- [ ] a2\n- [ ] a3 #low\n#### B\n- [ ] b1 #high\n    its note\n\n#### C\n### Low\n- [ ] l #low\n---\n### Done\n\n## Notes\n";
        let expected = "## Focus\n#### loose\n\n### Urgent\n\n### High\n- [ ] h0 #high\n#### A\n- [ ] a2 #high\n- [/] a1 #high\n#### B\n- [ ] b1 #high\n    its note\n\n#### C\n\n### Normal\n\n### Low\n- [ ] a3 #low\n- [ ] l #low\n\n### Parked\n\n---\n### Done\n\n## Notes\n";
        let out = focus(note);
        assert_eq!(out, expected);
        assert!(sweep_section(&out, |h| h.eq_ignore_ascii_case("Focus")).is_none());
    }

    // In each group of a lane, the `[/]` rows sort below the `[ ]` rows, each kind in its own
    // order, a row's indented lines moving with it; a group break keeps its rows on its side.
    // tests/integ/notes_save_sweep.bats ("a save sorts in-progress rows to the bottom of their
    // group") runs the same input through markdown.lua.
    #[test]
    fn golden_in_progress_rows_sort_to_the_bottom_of_their_group() {
        let note = "## Focus\n### Urgent\n- [/] p1 #urgent\n    - [ ] p1 child\n- [ ] a #urgent\n- [/] p2 #urgent\n- [ ] b #urgent\n---\n- [/] p3 #urgent\n- [ ] c #urgent\n\n- [/] p4 #urgent\n### Low\n- [ ] l #low\n    - [/] started child\n- [ ] m #low\n\n---\n### Done\n\n## Notes\n";
        let expected = "## Focus\n### Urgent\n- [ ] a #urgent\n- [ ] b #urgent\n- [/] p1 #urgent\n    - [ ] p1 child\n- [/] p2 #urgent\n---\n- [ ] c #urgent\n- [/] p3 #urgent\n\n- [/] p4 #urgent\n\n### High\n\n### Normal\n\n### Low\n- [ ] l #low\n    - [/] started child\n- [ ] m #low\n\n### Parked\n\n---\n### Done\n\n## Notes\n";
        let out = focus(note);
        assert_eq!(out, expected);
        assert!(sweep_section(&out, |h| h.eq_ignore_ascii_case("Focus")).is_none());
    }

    // Byte-for-byte the output the nvim BufWritePre sweep produces for the same input
    // (markdown.lua rebuild_focus_body), covering BOTH behaviours this module changed: a tag
    // inherited onto a line that carries a marker, and indented children staying with their
    // parent. The sibling golden in focus_sweep pins the no-marker, no-indent case; between
    // them the two implementations cannot drift without a test going red.
    #[test]
    fn golden_matches_the_nvim_buffer_sweep_with_markers_and_children() {
        let note = "## Focus\n- [ ] parent #urgent\n    - [ ] child\n    - [x] done child\n- [ ] outlook integration #high\n      needs OAuth2 first\n### Urgent\n- [ ] dropped <!-- pr:307 -->\n\n## Notes\nafter\n";
        let expected = "## Focus\n### Urgent\n- [ ] parent #urgent\n    - [ ] child\n    - [x] done child\n- [ ] dropped #urgent <!-- pr:307 -->\n\n### High\n- [ ] outlook integration #high\n      needs OAuth2 first\n\n### Normal\n\n### Low\n\n### Parked\n\n---\n### Done\n\n## Notes\nafter\n";
        assert_eq!(focus(note), expected);
    }
}
