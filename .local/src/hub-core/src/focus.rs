//! The Daily tab's reader: one note from `notes show --json` (the CLI resolves the target and
//! keeps it inside the notes), split so both hub surfaces draw the same thing. The daily note's
//! `## Focus` comes apart into its lanes (`### Urgent`, `### High`, `### Normal`, `### Low`, `### Done`; the
//! lines above them read as Low, where the sweep files them), the rollup block another profile's Focus is mirrored into
//! comes out on its own, and every other `##` section, plus the link footer, is a section to
//! fold. A note that is not a daily note has no Focus and is all sections.
//! Each lane and section carries the note line it starts on and the note line of every line of
//! its markdown, so a surface that edits one row changes that line of the note as read.
//! A day note's view also carries its briefing (`notes show --json` names it) and the links the
//! web nav lists as places.

use crate::session_actions::Runner;
use agent_core::lines::ROLLUP_START;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub target: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub label: crate::display::Shown,
    pub exists: bool,
}

/// The note as `notes show --json` prints it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub target: String,
    pub profile: String,
    pub path: String,
    /// Vault-relative, no `.md`: the form a `[[wikilink]]` to it takes.
    pub rel: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: crate::display::Shown,
    pub exists: bool,
    pub date: Option<String>,
    #[serde(rename = "prev")]
    pub prev_target: Option<String>,
    /// The next day's note as a link target: an address, not words.
    #[serde(rename = "next")]
    pub next_target: Option<String>,
    /// The base `notes put --base` takes to save over this read.
    pub hash: String,
    /// The note's markdown source, whole.
    #[serde(rename = "markdown")]
    pub body_md: String,
    pub links: Vec<Link>,
    /// The day's briefing as a link target, on a daily note whose day has one.
    #[serde(rename = "brief")]
    pub brief_target: Option<String>,
}

/// One task line: `state` is `' '` open, `'/'` doing, `'x'` done; `depth` its indent level.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub state: char,
    pub text: crate::display::Shown,
    pub depth: usize,
}

/// A lane of Focus: its heading and its lines, both as markdown for the web and as items for
/// the terminal. `line` is the note line (from 0) of its heading, and `lines[i]` the note line
/// of line `i` of `markdown`, which skips the placeholder rows and the blank ends it leaves out.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Lane {
    /// The lane its `###` heading names (`Urgent`, `Done`): the surfaces key rows and tints on it.
    #[serde(rename = "name")]
    pub lane: String,
    pub line: usize,
    pub lines: Vec<usize>,
    #[serde(rename = "markdown")]
    pub body_md: String,
    pub items: Vec<Item>,
    pub open: usize,
    pub done: usize,
}

/// A `##` section of the note other than Focus (`""` for what comes before the first one,
/// `"Links"` for the footer). `line` is the note line of its heading (of the footer's `---`, of
/// the first line below any front matter for the untitled top), `lines` as a lane's.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Section {
    pub title: crate::display::Shown,
    pub line: usize,
    pub lines: Vec<usize>,
    #[serde(rename = "markdown")]
    pub body_md: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Focus {
    pub lanes: Vec<Lane>,
    /// The mirrored block below the rollup sentinel, markdown; empty when there is none.
    #[serde(rename = "rollup")]
    pub rollup_md: String,
    pub open: usize,
    pub done: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct View {
    pub note: Note,
    /// None for a note with no `## Focus` section.
    pub focus: Option<Focus>,
    pub sections: Vec<Section>,
    /// The day's briefing, read whole, under a day note whose day has one.
    pub brief: Option<Box<View>>,
    /// The links the web nav lists as places: a day note's own, else today's note's; None when
    /// today's could not be read, so the nav keeps the ones it has.
    pub places: Option<Vec<Link>>,
    /// A day note's refs as one count line linking to that day on the Reports tab; None when the
    /// day has none or `notes report list` cannot be read, and then `## Refs` keeps its index link.
    pub reports: Option<crate::reports::DayLine>,
}

fn show(runner: &dyn Runner, target: &str) -> Result<String, String> {
    runner.run(&["notes", "show", "--json", "--", target].map(String::from))
}

/// Read the note `target` names (`daily`, `daily:YYYY-MM-DD`, or a wikilink target), with what
/// `around` adds.
pub fn read(runner: &dyn Runner, target: &str) -> Result<View, String> {
    view_of(runner, &show(runner, target)?)
}

/// The view of one `notes show --json` object (the shape `notes put` prints too), with what
/// `around` adds, so a write answers like a read.
pub fn view_of(runner: &dyn Runner, json: &str) -> Result<View, String> {
    Ok(around(runner, parse(json)?))
}

/// A view with its briefing, refs line and places read: the day's briefing and refs count under
/// a day note, and the nav's places (a day note's own links, else today's). A briefing, refs or a
/// today that cannot be read is left out (None), never an error: the note itself was read.
fn around(runner: &dyn Runner, mut v: View) -> View {
    let read_bare = |t: &str| show(runner, t).and_then(|j| parse(&j)).ok();
    if let Some(date) = v.note.date.clone() {
        v.places = Some(v.note.links.clone());
        v.brief = v
            .note
            .brief_target
            .as_deref()
            .and_then(read_bare)
            .map(Box::new);
        v.reports = crate::reports::day_line(runner, &date);
        if v.reports.is_some() {
            drop_index_link(&mut v.sections, &date);
        }
    } else {
        v.places = read_bare("daily").map(|d| d.note.links);
    }
    v
}

/// `## Refs` without the generated `- [[<refs>/<date>/_index]]` line `notes link-refs` writes,
/// which the refs count line stands in for; a Refs left empty goes. The lines the human added stay.
fn drop_index_link(sections: &mut Vec<Section>, date: &str) {
    let end = format!("/{date}/_index]]");
    let index = |l: &str| {
        let l = l.trim();
        l.starts_with("- [[") && l.ends_with(&end)
    };
    for s in sections.iter_mut().filter(|s| s.title == "Refs") {
        let kept: Vec<Ln> = s
            .lines
            .iter()
            .copied()
            .zip(s.body_md.lines())
            .filter(|l| !index(l.1))
            .collect();
        let (markdown, lines) = block(&kept);
        s.body_md = markdown;
        s.lines = lines;
    }
    sections.retain(|s| !(s.title == "Refs" && s.body_md.is_empty()));
}

/// The view of one `notes show --json` object, the shape `notes put` prints too.
pub fn parse(json: &str) -> Result<View, String> {
    let note: Note = serde_json::from_str(json).map_err(|e| format!("notes show --json: {e}"))?;
    Ok(build(note))
}

/// The task line `l` as an item, or None when it is not a checkbox line or is an empty
/// `- [ ] ` slot.
fn item(l: &str) -> Option<Item> {
    let indent = l.len() - l.trim_start().len();
    let rest = l.trim_start().strip_prefix("- [")?;
    let mut ch = rest.chars();
    let state = ch.next()?.to_ascii_lowercase();
    let text = ch.as_str().strip_prefix(']')?.trim();
    if !matches!(state, ' ' | '/' | 'x') || text.is_empty() {
        return None;
    }
    Some(Item {
        state,
        text: crate::display::Shown::note(text),
        depth: indent / 2,
    })
}

/// A note line: its number in the note (from 0) and its text.
type Ln<'a> = (usize, &'a str);

/// A block's lines as markdown and the note line of each, the blank lines at either end left out.
fn block(lines: &[Ln]) -> (String, Vec<usize>) {
    let words = |l: &Ln| !l.1.trim().is_empty();
    let start = lines.iter().position(words).unwrap_or(lines.len());
    let end = lines.iter().rposition(words).map_or(start, |i| i + 1);
    let kept = &lines[start..end];
    let text: Vec<&str> = kept.iter().map(|l| l.1).collect();
    (
        text.join("\n").trim().to_string(),
        kept.iter().map(|l| l.0).collect(),
    )
}

fn lane(name: &str, line: usize, lines: &[Ln]) -> Lane {
    let mut lines: Vec<Ln> = lines
        .iter()
        .filter(|l| l.1.trim() != "- [ ]")
        .copied()
        .collect();
    // The `---` that sets Done apart is layout, not a line of any lane.
    while lines
        .last()
        .is_some_and(|l| matches!(l.1.trim(), "" | "---"))
    {
        lines.pop();
    }
    let items: Vec<Item> = lines.iter().filter_map(|l| item(l.1)).collect();
    let tops = items.iter().filter(|i| i.depth == 0);
    let done = tops.clone().filter(|i| i.state == 'x').count();
    let (markdown, lines) = block(&lines);
    Lane {
        lane: name.to_string(),
        line,
        lines,
        body_md: markdown,
        open: tops.count() - done,
        done,
        items,
    }
}

/// Hand the lines above the first lane to Low, ahead of its own so a row added at the lane's
/// end stays in it. Until the next sweep files them, a note can hold such lines, and a past day
/// keeps them; a note with no Low lane gets one ahead of Done, on the `## Focus` line.
fn fold_into_low(top: Lane, lanes: &mut Vec<Lane>) {
    if top.body_md.is_empty() {
        return;
    }
    let Some(low) = lanes
        .iter_mut()
        .find(|l| l.lane.eq_ignore_ascii_case("low"))
    else {
        let at = lanes
            .iter()
            .position(|l| l.lane.eq_ignore_ascii_case("done"))
            .unwrap_or(lanes.len());
        let lane = "Low".to_string();
        lanes.insert(at, Lane { lane, ..top });
        return;
    };
    low.body_md = match low.body_md.as_str() {
        "" => top.body_md,
        own => format!("{}\n{own}", top.body_md),
    };
    low.lines.splice(0..0, top.lines);
    low.items.splice(0..0, top.items);
    low.open += top.open;
    low.done += top.done;
}

/// `## Focus` from its heading's note line `head` and the lines below it.
fn focus(head: usize, lines: &[Ln]) -> Focus {
    let (authored, rollup) = match lines.iter().position(|l| l.1.trim() == ROLLUP_START) {
        Some(i) => (&lines[..i], block(&lines[i + 1..]).0),
        None => (lines, String::new()),
    };
    let mut lanes = Vec::new();
    let mut name = "";
    let mut line = head;
    let mut start = 0;
    for (i, l) in authored.iter().enumerate() {
        if let Some(h) = l.1.strip_prefix("### ") {
            lanes.push(lane(name, line, &authored[start..i]));
            name = h.trim();
            line = l.0;
            start = i + 1;
        }
    }
    lanes.push(lane(name, line, &authored[start..]));
    let top = lanes.remove(0);
    fold_into_low(top, &mut lanes);
    let open = lanes.iter().map(|l| l.open).sum();
    let done = lanes.iter().map(|l| l.done).sum();
    Focus {
        lanes,
        rollup_md: rollup,
        open,
        done,
    }
}

/// Split a note into its Focus and its other sections.
pub fn build(note: Note) -> View {
    let md = note.body_md.clone();
    let mut lines: Vec<Ln> = md.lines().enumerate().collect();
    // Front matter is for tools, not for reading.
    if lines.first().map(|l| l.1.trim()) == Some("---") {
        if let Some(end) = lines.iter().skip(1).position(|l| l.1.trim() == "---") {
            lines.drain(..end + 2);
        }
    }
    let mut focus_view = None;
    let mut sections = Vec::new();
    let mut title = String::new();
    let mut head = lines.first().map_or(0, |l| l.0);
    let mut start = 0;
    let flush = |title: &str,
                 head: usize,
                 body: &[Ln],
                 sections: &mut Vec<Section>,
                 fv: &mut Option<Focus>| {
        if title.eq_ignore_ascii_case("focus") {
            *fv = Some(focus(head, body));
            return;
        }
        // The note's `# title` is the page heading already.
        let body: Vec<Ln> = body
            .iter()
            .filter(|l| !(title.is_empty() && l.1.starts_with("# ")))
            .copied()
            .collect();
        let (markdown, lines) = block(&body);
        if !markdown.is_empty() {
            sections.push(Section {
                title: crate::display::Shown::name(title),
                line: head,
                lines,
                body_md: markdown,
            });
        }
    };
    for i in 0..lines.len() {
        let l = lines[i];
        let footer = l.1.trim() == "---" && lines.get(i + 1).is_some_and(|n| n.1.contains("[["));
        let next = if let Some(h) = l.1.strip_prefix("## ") {
            h.trim().to_string()
        } else if footer {
            "Links".to_string()
        } else {
            continue;
        };
        flush(
            &title,
            head,
            &lines[start..i],
            &mut sections,
            &mut focus_view,
        );
        title = next;
        head = l.0;
        start = i + 1;
    }
    flush(
        &title,
        head,
        &lines[start..],
        &mut sections,
        &mut focus_view,
    );
    View {
        note,
        focus: focus_view,
        sections,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\ndate: 2026-11-05\ntags: [daily]\n---\n\n# 2026-11-05\n\n## Notes\nINGEST PIPELINE\n\n## Focus\n- [ ] \n\n### Urgent\n- [ ] add deep research #c1105 #urgent\n  - [ ] a child #c1105\n- [/] doing one #p:notes-cockpit #c1105 #urgent\n\n### High\n\n### Low\n\n---\n### Done\n- [x] water plants #c1101 #urgent\n- [x] ingest all #c1104 #high\n<!-- rollup:start -->\n### bnb\n- [ ] a bnb row\n\n## Refs\n- [[journal/refs/2026-11-05/work-ledger]]\n\n---\n- Backlog: [[journal/backlogs/fun]]\n- Board: [[lab/projects/board]]\n";

    fn note(md: &str) -> Note {
        Note {
            body_md: md.into(),
            exists: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_daily_focus_comes_apart_into_its_lanes_with_counts() {
        let v = build(note(NOTE));
        let f = v.focus.expect("a focus");
        let names: Vec<&str> = f.lanes.iter().map(|l| l.lane.as_str()).collect();
        assert_eq!(names, ["Urgent", "High", "Low", "Done"]);
        assert_eq!((f.open, f.done), (2, 2));
        let urgent = &f.lanes[0];
        assert_eq!(urgent.items.len(), 3);
        assert_eq!(urgent.items[1].depth, 1);
        assert_eq!(urgent.items[2].state, '/');
        assert!(
            !f.lanes[2].body_md.contains("---"),
            "the Done rule is layout"
        );
        assert_eq!(f.rollup_md, "### bnb\n- [ ] a bnb row");
    }

    #[test]
    fn the_lines_above_the_lanes_read_as_low() {
        let note_md = "## Focus\n- [ ] typed on top\nstray line\n\n### Urgent\n- [ ] fire #urgent\n\n### Low\n- [ ] someday #low\n\n---\n### Done\n";
        let f = build(note(note_md)).focus.expect("a focus");
        let names: Vec<&str> = f.lanes.iter().map(|l| l.lane.as_str()).collect();
        assert_eq!(names, ["Urgent", "Low", "Done"]);
        let low = &f.lanes[1];
        assert_eq!(
            low.body_md,
            "- [ ] typed on top\nstray line\n- [ ] someday #low"
        );
        assert_eq!(low.lines, [1, 2, 8], "each row keeps its note line");
        assert_eq!((low.open, low.items.len()), (2, 2));
        assert_eq!(low.line, 7, "the lane's own heading");
        assert_eq!(f.open, 3);
    }

    #[test]
    fn a_note_with_no_low_lane_gets_one_ahead_of_done() {
        let f = build(note("## Focus\n- [ ] a task\n\n---\n### Done\n- [x] b\n"))
            .focus
            .unwrap();
        let names: Vec<&str> = f.lanes.iter().map(|l| l.lane.as_str()).collect();
        assert_eq!(names, ["Low", "Done"]);
        assert_eq!(f.lanes[0].line, 0, "the `## Focus` line");
        let f = build(note("## Focus\n- [ ] only\n")).focus.unwrap();
        assert_eq!(f.lanes.len(), 1);
        assert_eq!(f.lanes[0].lane, "Low");
    }

    #[test]
    fn an_empty_slot_above_the_lanes_is_no_lane() {
        let f = build(note("## Focus\n- [ ] \n\n### Low\n")).focus.unwrap();
        assert_eq!(f.lanes.len(), 1);
        assert_eq!(f.lanes[0].body_md, "");
    }

    #[test]
    fn the_other_sections_and_the_footer_fold_on_their_own() {
        let v = build(note(NOTE));
        let titles: Vec<&str> = v.sections.iter().map(|s| s.title.text()).collect();
        assert_eq!(titles, ["Notes", "Refs", "Links"]);
        assert!(v.sections[2]
            .body_md
            .starts_with("- Backlog: [[journal/backlogs/fun]]"));
        assert!(
            !v.sections.iter().any(|s| s.body_md.contains("date: 2026")),
            "front matter is dropped"
        );
    }

    #[test]
    fn a_note_with_no_focus_is_all_sections() {
        let v = build(note(
            "# Outbox\n\nOne per line.\n\n## Outbox\n- [ ] a line\n",
        ));
        assert!(v.focus.is_none());
        assert_eq!(
            v.sections[0],
            Section {
                title: crate::display::Shown::name(""),
                line: 0,
                lines: vec![2],
                body_md: "One per line.".into()
            }
        );
        assert_eq!(v.sections[1].title, "Outbox");
    }

    #[test]
    fn a_focus_with_no_lanes_reads_as_low() {
        let v = build(note("## Focus\n- [ ] one\n- [x] two\npasted prose\n"));
        let f = v.focus.unwrap();
        assert_eq!(f.lanes.len(), 1);
        assert_eq!(f.lanes[0].lane, "Low");
        assert_eq!((f.open, f.done), (1, 1));
        assert!(f.lanes[0].body_md.contains("pasted prose"));
    }

    /// Each line of every lane's and section's markdown is the note line its map names.
    fn lines_match(v: &View) {
        let note: Vec<&str> = v.note.body_md.lines().collect();
        let f = v.focus.as_ref().map_or(vec![], |f| f.lanes.clone());
        let blocks = f
            .iter()
            .map(|l| (&l.body_md, &l.lines))
            .chain(v.sections.iter().map(|s| (&s.body_md, &s.lines)));
        for (md, lines) in blocks {
            assert_eq!(md.lines().count(), lines.len(), "{md:?}");
            for (m, &n) in md.lines().zip(lines) {
                assert_eq!(note[n].trim(), m.trim(), "line {n}");
            }
        }
    }

    #[test]
    fn each_lane_and_section_knows_its_lines_in_the_note() {
        let v = build(note(NOTE));
        lines_match(&v);
        let f = v.focus.as_ref().unwrap();
        let at = |i: usize| (f.lanes[i].line, f.lanes[i].lines.clone());
        assert_eq!(at(0), (13, vec![14, 15, 16]), "Urgent");
        assert_eq!(at(1), (18, vec![]), "High is empty");
        assert_eq!(at(2), (20, vec![]), "Low ends at the Done rule");
        assert_eq!(at(3), (23, vec![24, 25]), "Done");
        let s: Vec<(usize, Vec<usize>)> = v
            .sections
            .iter()
            .map(|s| (s.line, s.lines.clone()))
            .collect();
        assert_eq!(s, [(7, vec![8]), (30, vec![31]), (33, vec![34, 35])]);
    }

    #[test]
    fn a_placeholder_row_inside_a_lane_is_skipped_by_the_line_map() {
        let v = build(note(
            "# Fri\n## Focus\n- [ ] loose\n### Urgent\n- [ ]\n- [ ] a\n- [ ]\n\n- [ ] b\n",
        ));
        lines_match(&v);
        let f = v.focus.unwrap();
        assert_eq!(f.lanes[0].body_md, "- [ ] a\n\n- [ ] b");
        assert_eq!(f.lanes[0].lines, [5, 7, 8]);
        assert_eq!((f.lanes[1].lane.as_str(), f.lanes[1].line), ("Low", 1));
        assert_eq!(f.lanes[1].lines, [2]);
    }

    /// `notes show --json` for each target it knows; any other target is the CLI's error.
    /// `notes report list` answers the `"report list"` entry, else fails as a CLI without it.
    struct Fake(Vec<(&'static str, &'static str)>);
    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            if argv[..3] == ["notes", "report", "list"] {
                assert_eq!(&argv[3..], ["--json", "--all", "--since", "2026-11-05"]);
                let found = self.0.iter().find(|(k, _)| *k == "report list");
                return found.map(|(_, j)| j.to_string()).ok_or("no report".into());
            }
            assert_eq!(&argv[..4], ["notes", "show", "--json", "--"]);
            let t = argv[4].as_str();
            let found = self.0.iter().find(|(k, _)| *k == t);
            found
                .map(|(_, j)| j.to_string())
                .ok_or(format!("'{t}' is outside the notes"))
        }
    }

    const DAY: &str = r##"{"rel":"journal/daily/2026-11-05","date":"2026-11-05","exists":true,"markdown":"# Thu\n","brief":"journal/refs/2026-11-05/briefing","links":[{"target":"outbox","exists":true}]}"##;
    const BRIEF: &str = r##"{"rel":"journal/refs/2026-11-05/briefing","exists":true,"markdown":"# Briefing\n## Needs you\n- one\n"}"##;

    #[test]
    fn read_passes_the_target_as_one_argument_and_carries_the_cli_error() {
        let ok = Fake(vec![(
            "status/inbox",
            r##"{"rel":"status/inbox","exists":true,"markdown":"# Inbox\n"}"##,
        )]);
        assert_eq!(read(&ok, "status/inbox").unwrap().note.rel, "status/inbox");
        assert!(read(&ok, "gone").unwrap_err().contains("outside"));
    }

    #[test]
    fn a_day_reads_its_briefing_and_lists_its_own_links_as_places() {
        let v = read(
            &Fake(vec![
                ("daily", DAY),
                ("journal/refs/2026-11-05/briefing", BRIEF),
            ]),
            "daily",
        )
        .unwrap();
        assert_eq!(v.places.as_ref().unwrap()[0].target, "outbox");
        let b = v.brief.expect("the briefing");
        assert_eq!(b.sections[0].title, "Needs you");
        assert!(b.brief.is_none() && b.places.is_none(), "read bare");
        // A briefing that cannot be read is left out; the day still reads.
        let v = read(&Fake(vec![("daily", DAY)]), "daily").unwrap();
        assert!(v.brief.is_none());
    }

    #[test]
    fn a_day_with_reports_has_their_count_line_in_place_of_the_index_link() {
        let day = r##"{"rel":"journal/daily/2026-11-05","date":"2026-11-05","exists":true,"markdown":"# Thu\n\n## Notes\nx\n\n## Refs\n- [[journal/refs/2026-11-05/_index]]\n- [[lab/mine]]\n"}"##;
        let list = concat!(
            r#"{"id":"2026-11-05-ups","kind":"report","date":"2026-11-05","slug":"ups","title":"UPS","stream":true}"#,
            "\n",
            r#"{"id":"2026-11-05-briefing","kind":"digest","date":"2026-11-05","slug":"briefing","title":"Briefing","read":"2026-11-05T09:00:00-08:00","stream":true}"#,
        );
        let v = read(&Fake(vec![("daily", day), ("report list", list)]), "daily").unwrap();
        let r = v.reports.expect("the refs line");
        assert_eq!(r.text, "1 report, 1 unread, 1 digest");
        assert_eq!(r.link.href(), "#reports/2026-11-05");
        let refs = v.sections.iter().find(|s| s.title == "Refs").unwrap();
        assert_eq!(refs.body_md, "- [[lab/mine]]", "the human's line stays");
        assert_eq!(refs.lines, [7], "and keeps its note line");
        // Only the index link: Refs goes, the count line stands in for it.
        let only = r##"{"rel":"journal/daily/2026-11-05","date":"2026-11-05","exists":true,"markdown":"# Thu\n\n## Refs\n- [[journal/refs/2026-11-05/_index]]\n"}"##;
        let v = read(&Fake(vec![("daily", only), ("report list", list)]), "daily").unwrap();
        assert!(!v.sections.iter().any(|s| s.title == "Refs"));
        // No report list: the index link stays the way in.
        let v = read(&Fake(vec![("daily", day)]), "daily").unwrap();
        assert!(v.reports.is_none());
        let refs = v.sections.iter().find(|s| s.title == "Refs").unwrap();
        assert!(refs
            .body_md
            .starts_with("- [[journal/refs/2026-11-05/_index]]"));
    }

    #[test]
    fn another_note_lists_todays_links_as_places_and_has_no_briefing() {
        let inbox = r##"{"rel":"status/inbox","exists":true,"markdown":"# Inbox\n"}"##;
        let v = read(
            &Fake(vec![("status/inbox", inbox), ("daily", DAY)]),
            "status/inbox",
        )
        .unwrap();
        assert_eq!(v.places.as_ref().unwrap()[0].target, "outbox");
        assert!(v.brief.is_none());
        let v = read(&Fake(vec![("status/inbox", inbox)]), "status/inbox").unwrap();
        assert!(v.places.is_none(), "no today: places unknown, no error");
    }
}
