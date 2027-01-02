//! The board as the gate verb reads it: `notes board --json` rows (their gate tags, state, brief) and the
//! writers waiting untriaged in its inbox. A row id's state is read through the dup-closed rows it was
//! folded into (rows_state). Pure over the parsed JSON; only `read` runs `notes`.

use fleet_base::json::{self, Value};
use std::collections::{BTreeSet, HashMap};
use std::process::{Command, Stdio};

/// The program that reads the board: on the PATH, as the bash verbs call it.
pub(crate) const NOTES: &str = "notes";

/// How many times a dup-closed row is followed to the row it was folded into (rows_state).
pub const DUP_HOPS: usize = 4; // mechanism: a fold chain longer than this is a loop the board should not hold

/// One board row: what a gate reads of it.
#[derive(Debug, Default, Clone)]
pub struct Row {
    pub id: Option<String>,
    pub state: String,
    pub marker: String,
    /// `.dup` as jq interpolates it, none when the row was not folded.
    pub dup: Option<String>,
    /// The tags as written (`.tags_cased`, else `.tags`): a gate's value is data, so its case stays.
    pub tags: Vec<String>,
    pub title: String,
    /// The title and details on one line (newlines and the unit separator read as spaces).
    pub brief: String,
    /// Its `goal:` detail, without the word: what is true once the row is done.
    pub goal: String,
    pub ty: String,
    pub project: String,
    pub owner: String,
    pub profile: String,
    /// The local day it was filed, `YYYY-MM-DD`.
    pub filed: String,
    /// The queue item it is the row of: its last `item: <slug>` detail, empty with none.
    pub item: String,
}

impl Row {
    pub fn open(&self) -> bool {
        self.state == "open" || self.state == "doing"
    }
}

/// The board as `notes board --json` printed it.
#[derive(Debug, Default)]
pub struct Board {
    pub rows: Vec<Row>,
    /// The open rows of each sheet's `## Waiting`, when read with `--waiting` ([`read_live`]): held
    /// off the board until their gates clear.
    pub waiting: Vec<Row>,
    /// The open Tasks rows aimed at a release past their project's open version, when read with
    /// `--later` (`agent-queue held-tasks`).
    pub later: Vec<Row>,
    /// The raw lines waiting in the outbox or a project's inbox.
    pub inbox: Vec<String>,
    /// The queue item each of those lines is to be the row of (`.item`), for the lines that name one.
    pub inbox_items: Vec<String>,
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::Null) | None => String::new(),
        Some(x) => x.text(),
    }
}

/// Feed row `v`'s tags as written (`.tags_cased`, else `.tags`): an ask id keeps its case, so a gate read
/// from the lowercased `.tags` names an ask that does not exist.
pub(super) fn row_tags(v: &Value) -> Vec<&str> {
    let tags = match v.get("tags_cased") {
        Some(Value::Null | Value::Bool(false)) | None => v.get("tags"),
        t => t,
    };
    tags.map(|t| t.items().iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// The first `goal:` line of a row's details or an item's body, without the word; empty when none.
pub(crate) fn goal_of<'a>(mut lines: impl Iterator<Item = &'a str>) -> &'a str {
    lines
        .find_map(|l| l.trim().strip_prefix("goal:"))
        .map_or("", str::trim)
}

fn row(v: &Value) -> Row {
    let details = v
        .get("details")
        .map(|d| d.items().iter().map(Value::text).collect::<Vec<_>>())
        .unwrap_or_default();
    let goal = goal_of(details.iter().map(String::as_str)).to_string();
    let item = (details.iter().rev())
        .find_map(|d| d.strip_prefix("item: "))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let brief = std::iter::once(text(v, "text"))
        .chain(details)
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['\n', '\u{1f}'], " ");
    Row {
        id: match v.get("id") {
            Some(Value::Null) | None => None,
            Some(x) => Some(x.text()),
        },
        state: text(v, "state"),
        marker: text(v, "marker"),
        dup: match v.get("dup") {
            Some(Value::Null) | None => None,
            Some(x) => Some(x.text()),
        },
        tags: row_tags(v).into_iter().map(String::from).collect(),
        title: text(v, "text"),
        brief,
        goal,
        ty: text(v, "type"),
        project: text(v, "project"),
        owner: text(v, "owner"),
        profile: text(v, "profile"),
        filed: text(v, "filed"),
        item,
    }
}

/// The board in `json`; none when it is not one JSON value.
pub fn parse(json: &str) -> Option<Board> {
    json::parse(json).as_ref().map(of_value)
}

/// The board in a feed already parsed.
pub fn of_value(v: &Value) -> Board {
    Board {
        rows: v
            .get("rows")
            .map(|r| r.items().iter().map(row).collect())
            .unwrap_or_default(),
        waiting: v
            .get("waiting")
            .map(|r| r.items().iter().map(row).collect())
            .unwrap_or_default(),
        later: v
            .get("later")
            .map(|r| r.items().iter().map(row).collect())
            .unwrap_or_default(),
        inbox: v
            .get("inbox")
            .and_then(|i| i.get("lines"))
            .map(|l| l.items().iter().map(|x| text(x, "raw")).collect())
            .unwrap_or_default(),
        inbox_items: v
            .get("inbox")
            .and_then(|i| i.get("lines"))
            .map(|l| l.items().iter().map(|x| text(x, "item")).collect())
            .map(|l: Vec<String>| l.into_iter().filter(|i| !i.is_empty()).collect())
            .unwrap_or_default(),
    }
}

/// `notes [--profile P] board --json [--id K]...`: none when notes fails, prints nothing or prints
/// no JSON. `notes` is a program name or path.
pub fn read(notes: &str, profile: &str, ids: &[String]) -> Option<Board> {
    read_with(notes, profile, ids, &[])
}

/// [`read`] with `--waiting`: the board's rows and the rows held in Waiting, whose gates a pass
/// reads with the board's to release them (plan ar-10439 P2).
pub fn read_live(notes: &str, profile: &str) -> Option<Board> {
    read_with(notes, profile, &[], &["--waiting"])
}

/// [`read`] with these feed flags (`--waiting`, `--later`).
pub fn read_with(notes: &str, profile: &str, ids: &[String], flags: &[&str]) -> Option<Board> {
    let mut cmd = Command::new(notes);
    if !profile.is_empty() {
        cmd.args(["--profile", profile]);
    }
    cmd.args(["board", "--json"]).args(flags);
    for id in ids {
        cmd.args(["--id", id]);
    }
    let out = fleet_base::output(cmd.stdin(Stdio::null()).stderr(Stdio::null())).ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// Every gate tag of the open rows, Waiting's included, each once, in code point order.
pub fn open_tags(b: &Board) -> Vec<String> {
    b.rows
        .iter()
        .chain(&b.waiting)
        .filter(|r| r.open())
        .flat_map(|r| r.tags.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The `#from/<writer>` of every line waiting in the outbox or an inbox, lower-cased, each once: the
/// queue item a session's follow-up came from. The state of an `#outbox/<slug>` gate.
pub fn outbox_writers(b: &Board) -> BTreeSet<String> {
    b.inbox.iter().flat_map(|l| line_writers(l)).collect()
}

/// Whether a row is on its way to the item `slug`: a line waiting for triage names it (`item: <slug>`), or
/// an open row does that triage filed and has not linked yet. Read with `--waiting` ([`read_live`]), since a
/// gated row is filed there.
pub fn row_coming(b: &Board, slug: &str) -> bool {
    b.inbox_items.iter().any(|i| i == slug)
        || (b.rows.iter().chain(&b.waiting)).any(|r| r.open() && r.item == slug)
}

/// The tag that marks an outbox line the blocker of the row its session returned on it
/// (`agent-queue return --gate outbox/<slug>`): the reason "it blocks another agent's work".
pub const BLOCKER_TAG: &str = "#why/blocks-work";

/// What triage's filing of a line from `<slug>` does to the rows gated `#outbox/<slug>`: none when the
/// line is no blocker (it does not carry BLOCKER_TAG while a line from `<slug>` that does still waits),
/// else whether the gate leaves them (true) or stays beside their new `#after/` (false). A marked line
/// clears it once no other marked line from `<slug>` waits, whatever unmarked lines still do; an item
/// with no marked line gates on every line, so the gate stays while any of them waits.
pub fn outbox_regate(b: &Board, slug: &str, blocker: bool) -> Option<bool> {
    let slug = slug.to_ascii_lowercase();
    let from: Vec<&String> = b
        .inbox
        .iter()
        .filter(|l| line_writers(l).contains(&slug))
        .collect();
    let marked = from.iter().any(|l| {
        l.split_whitespace()
            .any(|w| w.eq_ignore_ascii_case(BLOCKER_TAG))
    });
    match (blocker, marked) {
        (false, true) => None,
        (true, m) => Some(!m),
        (false, false) => Some(from.is_empty()),
    }
}

/// The `#from/<writer>` tags of one line, lower-cased, trailing dots and dashes trimmed, less any
/// writer the line itself waits on (`#outbox/<writer>`): a session's plan phase added `--after
/// outbox/<its own item>` is stamped `#from/<that item>` by notes, yet it is the row waiting on that
/// follow-up, never the follow-up, so it neither keeps the gate pending nor clears it (ar-10402).
fn line_writers(line: &str) -> Vec<String> {
    let waits = line_tags(line, "#outbox/");
    line_tags(line, "#from/")
        .into_iter()
        .filter(|w| !waits.contains(w))
        .collect()
}

/// The values of one line's `<prefix><value>` tags (prefix like `#from/`, matched in any case, led by
/// a space or the line's start), lower-cased, trailing dots and dashes trimmed.
fn line_tags(line: &str, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let n = prefix.len();
    let mut i = 0;
    while let Some(at) = line[i..].find('#') {
        let p = i + at;
        let is_tag = line
            .get(p..p + n)
            .is_some_and(|t| t.eq_ignore_ascii_case(prefix));
        let lead = line[..p]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        if !is_tag || !lead {
            i = p + 1;
            continue;
        }
        let rest = &line[p + n..];
        let len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
            .count();
        if len > 0 {
            out.push(
                rest[..len]
                    .trim_end_matches(['.', '-'])
                    .to_ascii_lowercase(),
            );
        }
        i = p + n + len;
    }
    out
}

/// A row id's state from the rows it names: open (open or doing) beats done beats a dup-closed row
/// (`dup:<row>`), and a row only dropped reads dropped. An id listed twice (a sheet and a version
/// note) is one answer.
pub fn states(b: &Board) -> HashMap<String, String> {
    let mut by: Vec<(&str, Vec<String>)> = Vec::new();
    for r in &b.rows {
        let Some(id) = r.id.as_deref() else { continue };
        let s = if r.open() {
            "open".to_string()
        } else if r.marker.split(' ').any(|w| w.starts_with("dropped:")) {
            "dropped".to_string()
        } else if let Some(d) = &r.dup {
            format!("dup:{d}")
        } else {
            "done".to_string()
        };
        match by.iter_mut().find(|(i, _)| *i == id) {
            Some((_, v)) => v.push(s),
            None => by.push((id, vec![s])),
        }
    }
    by.into_iter()
        .map(|(id, v)| {
            let st = if v.iter().any(|s| s == "open") {
                "open".to_string()
            } else if v.iter().any(|s| s == "done") {
                "done".to_string()
            } else {
                v.iter()
                    .find(|s| s.starts_with("dup:"))
                    .cloned()
                    .unwrap_or_else(|| "dropped".into())
            };
            (id.to_string(), st)
        })
        .collect()
}

/// `notes board --json --id` of these rows' keys (the part after the last `:`), each asked once.
/// None when there is no key or the board cannot be read.
pub fn read_ids(notes: &str, profile: &str, ids: &[String]) -> Option<Board> {
    let mut seen = BTreeSet::new();
    let keys: Vec<String> = ids
        .iter()
        .map(|k| k.rsplit(':').next().unwrap_or(k).to_string())
        .filter(|k| !k.is_empty() && seen.insert(k.clone()))
        .collect();
    if keys.is_empty() {
        return None;
    }
    read(notes, profile, &keys)
}

/// What rows_state read of the rows asked.
#[derive(Debug, Default)]
pub struct RowsState {
    /// Each row's state ([`states`]); an id the board does not find has no entry.
    pub states: HashMap<String, String>,
    /// The open ones' rows.
    pub open: HashMap<String, Row>,
    /// Whether a read failed.
    pub unread: bool,
}

/// The state of each row `ids` names, followed through the dup-closed rows they were folded into, up
/// to `DUP_HOPS` reads.
pub fn rows_state(notes: &str, ids: &[String]) -> RowsState {
    let mut out = RowsState::default();
    let mut more: Vec<String> = ids.to_vec();
    for _ in 0..DUP_HOPS {
        if more.is_empty() {
            break;
        }
        let Some(b) = read_ids(notes, "", &more) else {
            out.unread = true;
            return out;
        };
        out.states.extend(states(&b));
        let open = b.rows.into_iter().filter(Row::open);
        out.open
            .extend(open.filter_map(|r| Some((r.id.clone()?, r))));
        more = out
            .states
            .values()
            .filter_map(|v| v.strip_prefix("dup:").filter(|d| !d.is_empty()))
            .filter(|d| !out.states.contains_key(*d))
            .map(String::from)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    out
}

/// The `after/` gates of each open row in `b` by id: a closed row waits on nothing, and a gate on it is clear.
fn open_afters(b: &Board) -> HashMap<String, Vec<String>> {
    b.rows
        .iter()
        .filter(|r| r.open())
        .filter_map(|r| {
            let id = r.id.clone()?;
            let on = r
                .tags
                .iter()
                .filter_map(|t| t.strip_prefix("after/"))
                .map(String::from);
            Some((id, on.collect()))
        })
        .collect()
}

/// open_afters of the rows `ids` on the board of `profile`; none when it could not be read.
pub fn open_waits(notes: &str, profile: &str, ids: &[String]) -> HashMap<String, Vec<String>> {
    read(notes, profile, ids).map_or_else(HashMap::new, |b| open_afters(&b))
}

/// The path `own -> from -> ... -> own` when `from` waits on `own`, a list of names for one thing whose first is
/// the one shown, so a wait of `own` on `from` closes a cycle none of it could ever start from (ar-10491: a
/// return put #after/ar-10140 on ar-10164, whose own chain led back to it). `read` gives what each of the names
/// it is asked for waits on, one hop at a time; one it lacks waits on nothing.
pub(crate) fn walk(
    from: &str,
    own: &[String],
    mut read: impl FnMut(&[String]) -> HashMap<String, Vec<String>>,
) -> Option<String> {
    let shown = own.first()?;
    if from.is_empty() || own.iter().any(|o| o == from) {
        return None;
    }
    let mut back: HashMap<String, String> = HashMap::from([(from.to_string(), String::new())]);
    let mut level = vec![from.to_string()];
    while !level.is_empty() {
        let on = read(&level);
        let mut next = Vec::new();
        for id in &level {
            for t in on.get(id).into_iter().flatten() {
                if own.contains(t) {
                    // Back from the one that waits on own to `from` (whose parent is ""), then own at both ends.
                    let mut rev = vec![t.clone()];
                    let mut at = id.clone();
                    while !at.is_empty() {
                        rev.push(at.clone());
                        at = back.get(&at).cloned().unwrap_or_default();
                    }
                    rev.push(shown.clone());
                    rev.reverse();
                    return Some(rev.join(" -> "));
                }
                if !back.contains_key(t) {
                    back.insert(t.clone(), id.clone());
                    next.push(t.clone());
                }
            }
        }
        level = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(rows: &str, inbox: &str) -> Board {
        parse(&format!(
            "{{\"rows\":[{rows}],\"inbox\":{{\"lines\":[{inbox}]}}}}"
        ))
        .unwrap()
    }

    #[test]
    fn a_row_reads_its_tags_as_written_and_falls_back_to_the_lower_cased() {
        let b = board(
            r#"{"id":"a-1","state":"open","tags_cased":["ask/KxL6vp"],"tags":["ask/kxl6vp"]},
               {"id":"a-2","state":"open","tags":["rbw/f/n"]}"#,
            "",
        );
        assert_eq!(b.rows[0].tags, ["ask/KxL6vp"]);
        assert_eq!(b.rows[1].tags, ["rbw/f/n"]);
        assert_eq!(open_tags(&b), ["ask/KxL6vp", "rbw/f/n"]);
    }

    #[test]
    fn rows_state_keeps_the_open_rows_it_read_through_a_fold() {
        use crate::queue::writers::fixture::script;
        let s = fleet_base::test_util::Scratch::new("rows-state");
        let notes = script(
            &s.0.join("notes"),
            r#"case "$*" in
*a-1*) echo '{"rows":[{"id":"a-1","state":"done","dup":"a-2"},{"id":"a-3","state":"done"}]}' ;;
*) echo '{"rows":[{"id":"a-2","state":"doing","text":"fix(x): y","details":["z","goal: g h"],"filed":"2026-12-21"}]}' ;;
esac"#,
        );
        let r = rows_state(&notes, &["a-1".into(), "a-3".into()]);
        assert!(!r.unread);
        assert_eq!(r.states["a-1"], "dup:a-2");
        assert_eq!(r.states["a-2"], "open");
        assert_eq!(r.open.keys().collect::<Vec<_>>(), ["a-2"]);
        let row = &r.open["a-2"];
        assert_eq!(
            (row.title.as_str(), row.filed.as_str(), row.goal.as_str()),
            ("fix(x): y", "2026-12-21", "g h")
        );
        assert!(rows_state("/no/such/notes", &["a-1".into()]).unread);
    }

    #[test]
    fn a_row_is_coming_from_a_waiting_line_or_an_open_row_that_names_the_item() {
        let b = parse(
            r#"{"rows":[{"id":"a-1","state":"open","details":["item: quoted","item: filed"]},
                        {"id":"a-2","state":"done","details":["item: closed"]}],
                "waiting":[{"id":"a-3","state":"open","details":["item: gated"]}],
                "inbox":{"lines":[{"raw":"- [ ] x","item":"lined"},{"raw":"- [ ] y"}]}}"#,
        )
        .unwrap();
        for s in ["filed", "gated", "lined"] {
            assert!(row_coming(&b, s), "{s}");
        }
        for s in ["quoted", "closed", "none", ""] {
            assert!(!row_coming(&b, s), "{s}");
        }
    }

    #[test]
    fn the_open_tags_read_the_rows_held_in_waiting_too() {
        let b = parse(
            r#"{"rows":[{"id":"a-1","state":"open","tags":["after/a-9"]}],
                "waiting":[{"id":"a-2","state":"open","section":"waiting","tags":["ask/k1","after/a-9"]},
                           {"id":"a-3","state":"done","tags":["at/2026-12-20"]}]}"#,
        )
        .unwrap();
        assert_eq!(b.waiting.len(), 2);
        assert_eq!(open_tags(&b), ["after/a-9", "ask/k1"]);
        assert!(
            board("", "").waiting.is_empty(),
            "no --waiting, no Waiting rows"
        );
    }

    #[test]
    fn an_id_reads_open_then_done_then_dup_then_dropped() {
        let b = board(
            r#"{"id":"a","state":"done"},{"id":"a","state":"open"},
               {"id":"b","state":"done","dup":"a"},{"id":"b","state":"done","marker":"dropped:x"},
               {"id":"c","state":"done","marker":"x dropped:why"},
               {"id":"d","state":"done"},{"id":"d","state":"done","marker":"dropped:y"},
               {"id":"e","state":"done","dup":"a","marker":"dropped:z"},
               {"id":null,"state":"open"}"#,
            "",
        );
        let s = states(&b);
        assert_eq!(s["a"], "open");
        assert_eq!(s["b"], "dup:a");
        assert_eq!(s["c"], "dropped");
        assert_eq!(s["d"], "done");
        assert_eq!(s["e"], "dropped");
        assert_eq!(s.len(), 5);
        let b = board(r#"{"id":"f","state":"done","dup":"a"}"#, "");
        assert_eq!(states(&b)["f"], "dup:a");
    }

    #[test]
    fn the_outbox_writers_are_the_from_tags_of_the_waiting_lines() {
        let b = board(
            "",
            r##"{"raw":"- fix it #from/Ar-12 #prio/high"},{"raw":"#from/ab.cd-. and x#from/no"},
               {"raw":"a #FROM/up #from/ar-12"},{"raw":null},{"raw":"#from/"}"##,
        );
        let w: Vec<_> = outbox_writers(&b).into_iter().collect();
        assert_eq!(w, ["ab.cd", "ar-12", "up"]);
    }

    #[test]
    fn a_line_waiting_on_its_own_writer_is_no_follow_up_of_it() {
        // A plan phase a session added --after outbox/<its item>: notes stamps #from/<that item>.
        let b = board(
            "",
            r##"{"raw":"- feat(x): P3 runs #from/ar-1 #outbox/AR-1 #high"},{"raw":"- y #from/ar-2 #outbox/ar-1"}"##,
        );
        let w: Vec<_> = outbox_writers(&b).into_iter().collect();
        assert_eq!(w, ["ar-2"], "the waiter keeps no gate pending on itself");
        // NEGATIVE CONTROL: the real follow-up beside it still holds the gate, and filing it clears it.
        let real = board(
            "",
            r##"{"raw":"- fix(ci): the disk floor #from/ar-1"},{"raw":"- feat(x): P3 #from/ar-1 #outbox/ar-1"}"##,
        );
        assert!(outbox_writers(&real).contains("ar-1"));
        assert_eq!(outbox_regate(&real, "ar-1", false), Some(false));
        let left = board("", r##"{"raw":"- feat(x): P3 #from/ar-1 #outbox/ar-1"}"##);
        assert_eq!(outbox_regate(&left, "ar-1", false), Some(true));
    }

    #[test]
    fn a_marked_line_is_the_blocker_and_an_unmarked_one_waits_on_it_unless_none_is_marked() {
        let both = board(
            "",
            r##"{"raw":"- fix(ci): the restart #from/ar-1 #high #why/blocks-work"},
               {"raw":"- chore: a nice-to-have #from/ar-1 #low"},{"raw":"- other #from/ar-2"}"##,
        );
        // The nice-to-have filed first: the marked blocker still waits, so nothing moves onto it.
        assert_eq!(outbox_regate(&both, "AR-1", false), None);
        // The blocker filed first: the unmarked line still waiting does not keep the gate.
        let nice_left = board("", r##"{"raw":"- chore: a nice-to-have #from/ar-1 #low"}"##);
        assert_eq!(outbox_regate(&nice_left, "ar-1", true), Some(true));
        // Two marked blockers: the first filed leaves the gate beside its #after/ for the second.
        let two = board("", r##"{"raw":"- x #from/ar-1 #WHY/blocks-work"}"##);
        assert_eq!(outbox_regate(&two, "ar-1", true), Some(false));
        // No marked line: every line gates, so the gate stays while one waits and leaves with the last.
        let plain = board(
            "",
            r##"{"raw":"- y #from/ar-1"},{"raw":"- z #from/ar-12 #why/blocks-work"}"##,
        );
        assert_eq!(outbox_regate(&plain, "ar-1", false), Some(false));
        assert_eq!(outbox_regate(&board("", ""), "ar-1", false), Some(true));
    }

    #[test]
    fn the_brief_joins_the_title_and_details_on_one_line() {
        let b = board(
            r#"{"id":"a","state":"open","text":"t\nu","details":["d\u001fe","f"]}"#,
            "",
        );
        assert_eq!(b.rows[0].brief, "t u d e f");
    }

    #[test]
    fn walk_finds_the_path_back_to_the_row_and_only_through_open_rows() {
        // ar-10491: ar-10164 -> ar-10140 -> ar-10139 -> ar-10165 -> ar-10164.
        let b = parse(
            r#"{"rows":[{"id":"ar-10140","state":"open","tags":["after/ar-10139","of/ar-8003"]},
                        {"id":"ar-10139","state":"doing","tags":["after/ar-10165"]},
                        {"id":"ar-10165","state":"open","tags":["after/ar-10164","after/ar-9"]},
                        {"id":"ar-9","state":"done","tags":["after/ar-10164"]}]}"#,
        )
        .unwrap();
        let on = open_afters(&b);
        let mut reads = 0;
        let mut read = |_: &[String]| {
            reads += 1;
            on.clone()
        };
        let own = ["ar-10164".to_string()];
        assert_eq!(
            walk("ar-10140", &own, &mut read).as_deref(),
            Some("ar-10164 -> ar-10140 -> ar-10139 -> ar-10165 -> ar-10164")
        );
        assert_eq!(reads, 3, "one read a hop");
        // NEGATIVE CONTROL: a closed row's gate holds nothing, so no cycle runs through it.
        assert_eq!(walk("ar-9", &own, |_| on.clone()), None);
        // A row that waits on others but never back on own is no cycle, and a loop among them ends.
        let mut on2 = on.clone();
        on2.insert("ar-10165".into(), vec!["ar-10140".into()]);
        assert_eq!(walk("ar-10140", &own, |_| on2.clone()), None);
        // A failed read gives nothing, and proves nothing.
        assert_eq!(walk("ar-10140", &own, |_| HashMap::new()), None);
        assert_eq!(walk("ar-10164", &own, |_| on.clone()), None);
    }

    #[test]
    fn the_open_rows_asked_for_say_what_each_waits_on() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok(
            "board --json --id ar-9",
            r#"{"rows":[{"id":"ar-9","state":"open","tags":["after/ar-1","x","after/ar-2"]},
            {"id":"ar-8","state":"done","tags":["after/ar-1"]}]}"#,
        );
        let waits = open_waits(NOTES, "", &["ar-9".to_string()]);
        assert_eq!(waits.len(), 1, "{waits:?}");
        assert_eq!(waits["ar-9"], ["ar-1", "ar-2"]);
    }
}
