//! Which open phases of a session's plan the queue's items hold (collect/row.rs, its plan_items step): the
//! holder lines once a pass (holders: live items, gated and whole-plan board rows, done items whose
//! PR is in flight), and per row the next free phase or `queued:<slugs>`, with the session running
//! the first open phase and whether its holders are all still queued (plan_items).
//!
//! The plan's unchecked phases are queue items of their own: its next phase is not this session's.
//! An item that records `phases:` holds only those checklist numbers, so later phases queued while
//! this session works the next one do not make it queued (ar-267: agent-2 read DONE mid-phase 3
//! because phases 4 and on were items); one with no `phases:` whose task names one ("Phase 2 of",
//! "Phase Tailnet of": a number or the phase name's first word) holds that one, and one that names
//! none holds all (ar-2368: forgejo-hetzner-tailnet's "Phase Tailnet of" held all six open phases,
//! and two shepherds told its plan's session to close). An item whose task names this session (its
//! id's first 8 characters or its target, as a whole token) is a report about it, not a holder
//! (ar-2452: the bug-report item ar-2449 quoted the plan's path, held P3, and close --self read
//! "plan finished"). A misfire fails safe: the phase reads as next, never as queued. The plan is
//! queued only when every open phase is held; else its first free one is next. A read that fails is
//! named unreadable and the row blind, so tick logs no blink for it (ar-2905).

use super::fills::board_feed;
use super::git::pass_fill;
use super::handed::joined;
use super::own_prs::inflight_done;
use super::pass::Pass;
use crate::ere::Ere;
use crate::json::{self, Value};
use crate::queue::owners::{strip_icase, token, Item};

/// The open rows of a `notes board --json` feed.
fn open_rows(board: &Value) -> impl Iterator<Item = &Value> {
    board
        .at("rows")
        .items()
        .iter()
        .filter(|r| r.at("state").as_str() == Some("open"))
}

/// plan-phases.sh plan_gated_rows: each open board row with a gate tag (`gated_re`, BOARD_GATED_RE),
/// shaped as a queue item (`{slug: <row id>, task: <its brief>}`). agent-queue add --plan files a
/// phase whose wait is not met on its row, its brief naming the plan, so the row holds that phase as
/// a queued item did (ar-3121).
pub fn gated_rows(board: &Value, gated_re: &str) -> Vec<Value> {
    let gated = Ere::new(gated_re);
    open_rows(board)
        .filter(|r| {
            r.at("tags")
                .items()
                .iter()
                .any(|t| t.as_str().is_some_and(|t| gated.is_match(t)))
        })
        .map(|r| {
            Value::obj(vec![
                ("slug", r.at("id").clone()),
                ("task", Value::Str(joined(r.at("details"), "\n"))),
            ])
        })
        .collect()
}

/// plan-phases.sh row_plan: the first `/<path>.md` of "Run the open phases of the approved plan
/// <path>.md in order" in `details` (plan_row_task's sentence), the shortest path on one line.
fn row_plan(details: &str) -> Option<&str> {
    const LEAD: &str = "Run the open phases of the approved plan ";
    details.match_indices(LEAD).find_map(|(k, _)| {
        let rest = details[k + LEAD.len()..].strip_prefix('/')?;
        let (at, _) = rest.match_indices(".md in order").find(|(i, _)| *i > 0)?;
        let p = &details[k + LEAD.len()..k + LEAD.len() + 1 + at + 3];
        (!p.contains('\n')).then_some(p)
    })
}

/// plan-phases.sh plan_whole_rows: each open board row agent-queue add --plan filed for a whole plan,
/// as `{slug: <row id>, plan: <its path>}`: dispatch promotes the row into the plan's chain, so until
/// then the row holds every open phase of it, as the chain's items will (ar-5445).
pub fn whole_rows(board: &Value) -> Vec<Value> {
    open_rows(board)
        .filter_map(|r| {
            let details = joined(r.at("details"), " ");
            let plan = row_plan(&details)?.to_string();
            Some(Value::obj(vec![
                ("slug", r.at("id").clone()),
                ("plan", Value::Str(plan)),
            ]))
        })
        .collect()
}

/// The lines that can hold a phase of some plan (`Item::holds_any_plan`): the pass's live items
/// (`qall` up to a line it cannot read, as jq stops), gated and whole-plan board rows, and done
/// items whose PR is in flight (inflight_done). One `unreadable` line when the in-flight lines
/// cannot be read, which every row's read then names.
fn holder_lines(p: &Pass) -> String {
    let q = std::fs::read_to_string(p.file("qall")).unwrap_or_default();
    let mut lines: Vec<Value> = json::stream(&q)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .filter(|v| v.at("state").as_str() != Some("done"))
        .collect();
    if let Some(board) = json::parse(&board_feed(p.cache)) {
        lines.extend(gated_rows(&board, p.gated_re));
        lines.extend(whole_rows(&board));
    }
    for v in json::stream(&inflight_done(p)) {
        match v {
            Ok((v, _)) => lines.push(v),
            Err(_) => return "unreadable\n".into(),
        }
    }
    lines
        .iter()
        .filter(|v| Item::from_json(v).holds_any_plan())
        .map(|v| format!("{}\n", v.to_json()))
        .collect()
}

/// holder_lines, read once a pass into `plan_holders`, so each row's read scans about a third of
/// the queue (ar-8333).
pub fn holders(p: &Pass) -> String {
    pass_fill(&p.file("plan_holders"), || holder_lines(p))
}

/// The row a plan read is for: its plan file and its phase list's file (`plan`, `list`), its
/// dispatch tag's item (`own`), its own item slugs (`mine`, a comma list), its id's first 8
/// characters (`sid`) and its tmux target.
pub struct Row<'a> {
    pub plan: &'a str,
    pub list: &'a str,
    pub own: &'a str,
    pub mine: &'a str,
    pub sid: &'a str,
    pub target: &'a str,
}

/// An open phase: its number in the canonical plan, as text, and its name.
struct Open {
    n: String,
    name: String,
}

/// The open phases of `plj` (plan-facts' phase list), each number moved on by `base - 1` (a
/// pointer stub's phase 1 is its plan's phase `base`); None when `plj` is not a list.
fn open_phases(plj: &str, base: u64) -> Option<Vec<Open>> {
    let Value::Arr(phases) = json::parse(plj)? else {
        return None;
    };
    let text = |v: &Value| if v.truthy() { v.text() } else { String::new() };
    Some(
        phases
            .iter()
            .filter(|ph| ph.at("state").as_str() == Some("open"))
            .map(|ph| Open {
                n: match ph.at("n").as_f64() {
                    Some(n) => json::num(n + base as f64 - 1.0),
                    None => ph.at("n").text(),
                },
                name: text(ph.at("name")),
            })
            .collect(),
    )
}

/// Whether `w` stands as a whole token in `task`: some split point with no `[0-9A-Za-z]` against it
/// on either side, as jq's `test("[0-9A-Za-z]$")` reads a piece (its `$` also before a last newline).
fn names(task: &str, w: &str) -> bool {
    let alnum = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let ends = |s: &str| alnum(s.strip_suffix('\n').unwrap_or(s).chars().last());
    if w.is_empty() {
        return false;
    }
    let parts: Vec<&str> = task.split(w).collect();
    parts
        .windows(2)
        .any(|p| !ends(p[0]) && !alnum(p[1].chars().next()))
}

/// The first `(?i)\bphase (<t>) of ` word of `task` (`<t>` a `[^\s:,]+` run), lowercased.
fn phase_word(task: &str) -> Option<String> {
    task.char_indices().find_map(|(i, _)| {
        let bound = !task[..i]
            .chars()
            .next_back()
            .is_some_and(|p| p.is_alphanumeric() || p == '_');
        let r = strip_icase(&task[i..], "phase ").filter(|_| bound)?;
        let t = token(r);
        (t > 0 && strip_icase(&r[t..], " of ").is_some()).then(|| r[..t].to_ascii_lowercase())
    })
}

/// A holder of the row's plan: its slug, state, the `phases:` it records, the session it runs
/// in as `server/session`, and the phase its task names.
struct Holder {
    slug: String,
    queued: bool,
    phases: Vec<String>,
    ses: Option<String>,
    word: Option<String>,
}

impl Holder {
    fn of(v: &Value) -> Holder {
        let it = Item::from_json(v);
        let st = v.at("state");
        Holder {
            queued: !st.truthy() || st.as_str() == Some("queued"),
            phases: it
                .phases
                .split(' ')
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect(),
            ses: it
                .session
                .contains(':')
                .then(|| it.session.replacen(':', "/", 1)),
            word: phase_word(&it.task),
            slug: it.slug,
        }
    }

    /// Whether it holds open phase `o`: one of its `phases:`, else the phase its task names (by
    /// number, or the name's first word after any "Phase N." lead), else every phase.
    fn holds(&self, o: &Open) -> bool {
        if !self.phases.is_empty() {
            return self.phases.contains(&o.n);
        }
        let Some(t) = &self.word else {
            return true;
        };
        if t.bytes().all(|b| b.is_ascii_digit()) {
            let n = t.trim_start_matches('0');
            return o.n == if n.is_empty() { "0" } else { n };
        }
        let name = o.name.to_ascii_lowercase();
        let rest = name_after_number(&name);
        rest.strip_prefix(t.as_str())
            .is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()))
    }
}

/// `name` past a `^(phase +)?[0-9]+[.:)]? *` lead, unchanged without one.
fn name_after_number(name: &str) -> &str {
    let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after_phase = name
        .strip_prefix("phase")
        .map(|r| r.trim_start_matches(' '))
        .filter(|r| r.len() < name.len() - 5 && digits(r) > 0);
    let r = after_phase.unwrap_or(name);
    let d = digits(r);
    if d == 0 {
        return name;
    }
    let r = &r[d..];
    r.strip_prefix(['.', ':', ')'])
        .unwrap_or(r)
        .trim_start_matches(' ')
}

/// The items of `lines` (the pass's holders) that hold phases of the row's plan (`plan`, or its
/// canonical file `canon`), less its own items and those whose task names the session.
fn row_holders(lines: &[Value], row: &Row, canon: &str) -> Vec<Holder> {
    let mine = |s: &str| !row.mine.is_empty() && row.mine.split(',').any(|m| m == s);
    lines
        .iter()
        .filter(|v| {
            let it = Item::from_json(v);
            it.slug != row.own
                && !mine(&it.slug)
                && (it.holds_plan(row.plan) || it.holds_plan(canon))
                && !names(&it.task, row.sid)
                && !names(&it.task, row.target)
        })
        .map(Holder::of)
        .collect()
}

/// The row's next phase cell from its holders: `<first free phase>` or `queued:<holder slugs>`,
/// then the session running the first open phase (`-` for none) and `1` when every holder of
/// it is still queued (else `-`), tab-separated; None when no item holds an open phase.
fn next_cell(open: &[Open], it: &[Holder]) -> Option<String> {
    let holders: Vec<&Holder> = it
        .iter()
        .filter(|h| open.iter().any(|o| h.holds(o)))
        .collect();
    if holders.is_empty() {
        return None;
    }
    let first: Vec<&&Holder> = holders.iter().filter(|h| h.holds(&open[0])).collect();
    let run = first
        .iter()
        .find_map(|h| h.ses.clone())
        .unwrap_or_else(|| "-".into());
    let wq = if !first.is_empty() && first.iter().all(|h| h.queued) {
        "1"
    } else {
        "-"
    };
    let next = match open.iter().find(|o| !it.iter().any(|h| h.holds(o))) {
        Some(o) => o.name.clone(),
        None => {
            let slugs: Vec<&str> = holders.iter().map(|h| h.slug.as_str()).collect();
            format!("queued:{}", slugs.join(","))
        }
    };
    Some(format!("{next}\t{run}\t{wq}"))
}

/// The row's next-phase cell (next_cell) for plan `row.list` with phase list `plj`, or "" when no
/// item holds an open phase. Items match by file name, so a plan symlinked to its canonical name
/// (plan mode wrote one, the phases were queued under the other) matches either; a pointer stub
/// ("Phase N of <plan>.md") reads through to that plan, its open phases the canonical plan's phase N
/// on (2026-11-14). A holders file or phase list it cannot read names the plan unreadable and
/// the row blind, and reads "".
pub fn plan_items(p: &Pass, row: &Row, plj: &str, home: &str) -> String {
    let (canon, base) = crate::plans::pointer(row.list, home).unwrap_or_else(|| {
        let c = std::fs::canonicalize(row.list)
            .map(|c| c.to_string_lossy().into_owned())
            .unwrap_or_else(|_| row.list.to_string());
        (c, 1)
    });
    let lines: Result<Vec<Value>, _> = json::stream(&holders(p))
        .map(|v| v.map(|(v, _)| v))
        .collect();
    let (Ok(lines), Some(open)) = (lines, open_phases(plj, base)) else {
        p.unreadable(&format!("plan phases of {}", row.list));
        p.blind_row();
        return String::new();
    };
    next_cell(&open, &row_holders(&lines, row, &canon)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::fills::tests::pass;
    use super::*;
    use crate::test_util::{write, Scratch};

    const PLJ: &str = r#"[{"n":1,"name":"Phase 1. Base","state":"done"},{"n":2,"name":"Phase 2: Tailnet up","state":"open"},{"n":3,"name":"Phase 3 Docs","state":"open"}]"#;

    fn row<'a>(plan: &'a str, list: &'a str) -> Row<'a> {
        Row {
            plan,
            list,
            own: "own",
            mine: "m1,m2",
            sid: "abcd1234",
            target: "hub/x:1",
        }
    }

    fn holder(task: &str, phases: &str, state: &str) -> Holder {
        let v = json::parse(&format!(
            r#"{{"slug":"s","state":{state},"phases":"{phases}","task":"{task}","session":"hub:x:2"}}"#
        ))
        .unwrap();
        Holder::of(&v)
    }

    fn open(n: &str, name: &str) -> Open {
        Open {
            n: n.into(),
            name: name.into(),
        }
    }

    #[test]
    fn board_rows_hold_as_items_gated_by_tag_and_whole_by_brief() {
        let b = json::parse(concat!(
            r#"{"rows":[{"id":"r1","state":"open","tags":["after/p1"],"details":["Phase 2 of /p.md","go"]},"#,
            r#"{"id":"r2","state":"done","tags":["after/x"],"details":[]},"#,
            r#"{"id":"r3","state":"open","tags":["prio/high"],"details":["Run the open phases of the approved plan /a/b.md in order."]},"#,
            r#"{"id":"r4","state":"open","details":["Run the open phases of the approved plan a.md in order"]}]}"#
        ))
        .unwrap();
        let g: Vec<String> = gated_rows(&b, "^(after|pr)/")
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(g, [r#"{"slug":"r1","task":"Phase 2 of /p.md\ngo"}"#]);
        let w: Vec<String> = whole_rows(&b).iter().map(Value::to_json).collect();
        assert_eq!(w, [r#"{"slug":"r3","plan":"/a/b.md"}"#]);
        assert_eq!(
            row_plan("Run the open phases of the approved plan /a\n.md in order"),
            None
        );
    }

    #[test]
    fn a_session_is_named_only_as_a_whole_token() {
        assert!(names("about abcd1234, it", "abcd1234"));
        assert!(names("abcd1234\n", "abcd1234"));
        assert!(!names("xabcd1234", "abcd1234"));
        assert!(!names("abcd12345", "abcd1234"));
        assert!(!names("anything", ""));
        assert_eq!(
            phase_word("do Phase Tailnet of /p.md"),
            Some("tailnet".into())
        );
        assert_eq!(phase_word("subphase 2 of it"), None);
        assert_eq!(phase_word("phase 02, of it"), None);
    }

    #[test]
    fn an_item_holds_its_phases_else_the_phase_it_names_else_all() {
        let (two, three) = (open("2", "Phase 2: Tailnet up"), open("3", "Phase 3 Docs"));
        let h = holder("x", "3 4", "\"running\"");
        assert!(!h.holds(&two) && h.holds(&three) && !h.queued);
        assert_eq!(h.ses.as_deref(), Some("hub/x:2"));
        let h = holder("Phase 02 of /p.md", "", "null");
        assert!(h.holds(&two) && !h.holds(&three) && h.queued);
        let h = holder("Phase Tailnet of /p.md", "", "\"queued\"");
        assert!(h.holds(&two) && !h.holds(&three));
        assert!(!holder("Phase Tail of /p.md", "", "null").holds(&two));
        assert!(holder("no phase named", "", "\"\"").holds(&three));
        assert!(!holder("x", "", "\"\"").queued);
        assert_eq!(name_after_number("phase 3) docs"), "docs");
        assert_eq!(name_after_number("phase x"), "phase x");
        assert_eq!(name_after_number("12. a"), "a");
    }

    #[test]
    fn the_next_cell_is_the_first_free_phase_or_queued_when_all_are_held() {
        let ph = [open("2", "Phase 2: Tailnet up"), open("3", "Phase 3 Docs")];
        let held2 = holder("Phase 2 of /p.md", "", "null");
        assert_eq!(
            next_cell(&ph, &[held2]).as_deref(),
            Some("Phase 3 Docs\thub/x:2\t1")
        );
        let all = holder("x", "", "\"running\"");
        assert_eq!(
            next_cell(&ph, &[all]).as_deref(),
            Some("queued:s\thub/x:2\t-")
        );
        let later = holder("x", "3", "null");
        assert_eq!(
            next_cell(&ph, &[later]).as_deref(),
            Some("Phase 2: Tailnet up\t-\t-")
        );
        assert_eq!(next_cell(&ph, &[holder("x", "9", "null")]), None);
    }

    #[test]
    fn plan_items_reads_the_holders_once_and_skips_its_own_and_reports_about_it() {
        let s = Scratch::new("plan-items");
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, "");
        let plan = s.0.join("p.md");
        write(&plan, "# p\n");
        let pl = plan.to_string_lossy().into_owned();
        write(&s.0.join("board.json"), r#"{"rows":[]}"#);
        let q = |slug: &str, task: &str, st: &str| {
            format!(r#"{{"slug":"{slug}","state":"{st}","plan":"{pl}","task":"{task}"}}"#)
        };
        write(
            &s.0.join("qall"),
            &[
                q("own", "", "queued"),
                q("m2", "", "queued"),
                q("rep", "bug in abcd1234", "queued"),
                format!(r#"{{"slug":"old","state":"done","plan":"{pl}","pr":"o/r#1"}}"#),
                q("h", "Phase 2 of it", "queued"),
                r#"{"slug":"other","plan":"/elsewhere.md"}"#.into(),
                "not json".into(),
                q("late", "", "queued"),
            ]
            .join("\n"),
        );
        assert_eq!(
            plan_items(&p, &row(&pl, &pl), PLJ, "/home"),
            "Phase 3 Docs\t-\t1"
        );
        let kept = std::fs::read_to_string(s.0.join("plan_holders")).unwrap();
        assert_eq!(kept.lines().count(), 5, "{kept}");
        // the queue's bad line stops the live items there; inflight_done names its own read
        let named = std::fs::read_to_string(s.0.join("unreadable")).unwrap();
        assert_eq!(named, "done items' open PRs\n");
    }

    #[test]
    fn a_holders_file_or_phase_list_it_cannot_read_names_the_plan_and_blinds_the_row() {
        let s = Scratch::new("plan-items-bad");
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, "");
        write(&s.0.join("plan_holders"), "{\"slug\":\"a\"}\nunreadable\n");
        assert_eq!(plan_items(&p, &row("/p.md", "/p.md"), PLJ, "/home"), "");
        write(&s.0.join("plan_holders"), "");
        assert_eq!(plan_items(&p, &row("/p.md", "/p.md"), "{}", "/home"), "");
        let named = std::fs::read_to_string(s.0.join("unreadable")).unwrap();
        assert_eq!(named, "plan phases of /p.md\nplan phases of /p.md\n");
        assert!(s.0.join("blind_row").exists());
    }

    #[test]
    fn a_pointer_stub_reads_its_phases_as_the_plan_s_phase_n_on() {
        let s = Scratch::new("plan-items-ptr");
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, "");
        let (canon, stub) = (s.0.join("canon.md"), s.0.join("stub.md"));
        write(&canon, "# c\n");
        write(&stub, &format!("Phase 5 of {}\n", canon.display()));
        let cp = canon.to_string_lossy().into_owned();
        write(
            &s.0.join("plan_holders"),
            &format!(r#"{{"slug":"h","plan":"{cp}","phases":"6"}}"#),
        );
        let sp = stub.to_string_lossy().into_owned();
        let plj = r#"[{"n":1,"name":"One","state":"open"},{"n":2,"name":"Two","state":"open"}]"#;
        assert_eq!(plan_items(&p, &row(&sp, &sp), plj, "/home"), "One\t-\t-");
    }
}
