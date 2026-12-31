//! A plan answer read as the planned row: its brief lines, title, size, split and parent.

use super::super::link::Epic;
use super::super::model::{clean, jstr};
use super::super::rows::own_parent;
use super::pick::values;
use fleet_base::ere::Ere;
use serde_json::Value;

const START: &str = "INBOX-PLAN-START";
const END: &str = "INBOX-PLAN-END";

/// The first JSON object between `INBOX-PLAN-START` and `INBOX-PLAN-END`, as `sed -n
/// '/START/,/END/p' | sed '1d;$d' | jq -n inputs` reads it: None when none, or when any value
/// there does not parse.
pub(super) fn answer(out: &str) -> Option<Value> {
    let (mut kept, mut inside) = (Vec::new(), false);
    for l in out.lines() {
        if inside || l == START {
            kept.push(l);
            inside = !(inside && l == END);
        }
    }
    let body = kept
        .get(1..kept.len().saturating_sub(1))
        .unwrap_or_default()
        .join("\n");
    values(&body)?.into_iter().find(Value::is_object)
}

/// The last line of `s`, else `dflt` when `s` is empty (`tail -n 1 <<<"${s:-dflt}"`).
pub(super) fn tail<'a>(s: &'a str, dflt: &'a str) -> &'a str {
    let s = s.trim_end_matches('\n');
    if s.is_empty() {
        dflt
    } else {
        s.lines().last().unwrap_or("")
    }
}

/// Why a brief was not written: the fault, and whether it is the model's own "needs info"
/// refusal (declined) rather than a malformed plan.
pub(super) type Fault = (String, bool);

/// The brief's detail lines (notes-cli README "The brief") from answer `ans`: a goal, up to 3
/// ctx, out and check lines and up to 6 approach lines (3 in a backfill), and a `src:` stamp of
/// `day`. A backfill writes only the keys `row`'s details lack (edit --detail appends). Err: the
/// model's refusal ("needs info", never an invented check), no goal, or no check.
pub(super) fn plan_brief(
    row: &Value,
    ans: &Value,
    backfill: bool,
    day: &str,
) -> Result<Vec<String>, Fault> {
    let no = clean(&jstr(ans.get("refuse")), 160);
    if !no.is_empty() {
        return Err((format!("needs info: {no}"), true));
    }
    let key = Ere::new("^(goal|check|ctx|out|approach|src): ");
    let details = row["details"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let has: Vec<String> = if backfill {
        details.map(|d| key.group(d, 1)).collect()
    } else {
        vec![]
    };
    let lacks = |k: &str| !has.iter().any(|h| h == k);
    let mut dets = Vec::new();
    if lacks("goal") {
        let goal = clean(&jstr(ans.get("goal")), 200);
        if goal.is_empty() {
            return Err(("the plan had no goal".into(), false));
        }
        dets.push(format!("goal: {goal}"));
    }
    let approach = if backfill { 3 } else { 6 };
    for (from, to, n) in [
        ("ctx", "ctx", 3),
        ("out", "out", 3),
        ("approach", "approach", approach),
    ] {
        if lacks(to) {
            brief_lines(ans, from, to, n, &mut dets);
        }
    }
    if lacks("check") && brief_lines(ans, "checks", "check", 3, &mut dets) == 0 {
        return Err(("the plan had no check".into(), false));
    }
    if lacks("src") {
        dets.push(format!("src: inbox-plan {day}"));
    }
    Ok(dets)
}

/// Append `<to>: <line>` for each line of the first `n` strings of the answer's `from` list;
/// the count appended.
fn brief_lines(ans: &Value, from: &str, to: &str, n: usize, dets: &mut Vec<String>) -> usize {
    let items = ans[from]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(n);
    let lines: Vec<String> = items
        .flat_map(str::lines)
        .map(|l| clean(l, 200))
        .filter(|l| !l.is_empty())
        .collect();
    dets.extend(lines.iter().map(|l| format!("{to}: {l}")));
    lines.len()
}

/// The split rows of a plan answer: a row, or `row<US>goal<US>check` for a split item the model
/// briefed ({row, goal, check}), control characters made spaces. At most six.
pub(super) fn split_rows(ans: &Value) -> Vec<String> {
    let s = |v: Option<&Value>| {
        jstr(v)
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
    };
    let blank = |r: &str| r.trim().is_empty();
    let row = |v: &Value| match v {
        Value::Object(_) => Some(s(v.get("row")))
            .filter(|r| !blank(r))
            .map(|r| format!("{r}\x1f{}\x1f{}", s(v.get("goal")), s(v.get("check")))),
        Value::String(_) => Some(s(Some(v))).filter(|r| !blank(r)),
        _ => None,
    };
    ans["split"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(row)
        .take(6)
        .collect()
}

/// Why a plan leaves a row at size l, which dispatch parks in a hold nothing revisits (ar-7214):
/// no size of s, m or l, an l plan with fewer than 2 split rows, or an l split row.
pub(super) fn split_fault(size: &str, rows: &[String]) -> Option<String> {
    const BY_HAND: &str = "(split the row by hand, or edit its words to plan it again)";
    if size.is_empty() {
        return Some("the plan names no size of s, m or l".into());
    }
    if size == "l" && rows.len() < 2 {
        return Some(format!(
            "the plan is size l with no split of 2 to 6 rows of size s or m {BY_HAND}"
        ));
    }
    let l = Ere::new("(^|[[:space:]])#size/l([^[:alnum:]_/-]|$)");
    let r = rows
        .iter()
        .map(|r| r.split('\x1f').next().unwrap_or(""))
        .find(|r| l.is_match(&r.to_lowercase()))?;
    Some(format!(
        "the plan's split has a size l row: {} {BY_HAND}",
        clean(r, 80)
    ))
}

/// The line as written, its leading #tags moved after its title, when that title opens with a
/// key fleet-bench files a red row by (fleet_store::board_keys); None for any other line. Such a row
/// keeps its words, uncut: board_upsert finds a red's row by its key, so a model's title left the
/// next red of the same runner with no row, and it filed a twin (ar-9290, ar-9301, ar-9306).
pub(super) fn keyed_title(t: &str) -> Option<String> {
    let tags = Ere::new(fleet_store::board_keys::BOARD_TAGS_ERE).group(t, 0);
    let rest = &t[tags.len()..];
    if !Ere::new(fleet_store::board_keys::BOARD_KEY_ERE).is_match(rest) {
        return None;
    }
    let tags = tags.strip_suffix(' ').unwrap_or(&tags);
    Some(if tags.is_empty() {
        rest.to_string()
    } else {
        format!("{rest} {tags}")
    })
}

/// The model's row without the words the planner or the writer sets (#plan, #go, #requested, a
/// size, a parent), one space apart.
pub(super) fn plan_words(row: &str) -> String {
    let set = |w: &&str| {
        let w = w.to_lowercase();
        ["#plan", "#go", "#requested"].contains(&w.as_str())
            || w.starts_with("#size/")
            || w.starts_with("#of/")
    };
    row.split_whitespace()
        .filter(|w| !set(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The planned row's parent: the line's own #of/ when it names an open row of `p` (a session
/// splitting an L row files its children under it), unless [`reparent`] moves it onto the epic
/// the plan names.
pub(super) fn plan_parent(
    p: &str,
    text: &str,
    ans: &Value,
    board: &Value,
    epics: &[Epic],
) -> String {
    let parent = own_parent(text, p, board).unwrap_or_default();
    let epic = jstr(ans.get("epic"));
    if reparent(p, &parent, &epic, epics) {
        epic
    } else {
        parent
    }
}

/// Whether a row under `cur` moves to epic `new`, an open epic of `p`: an unparented row takes
/// any, one under its standing epic ("... to standard") only a feature epic.
pub(super) fn reparent(p: &str, cur: &str, new: &str, epics: &[Epic]) -> bool {
    let standing = |id: &str| {
        let title = |e: &&Epic| e.line.splitn(3, '\t').nth(2).unwrap_or("").to_lowercase();
        epics
            .iter()
            .filter(|e| e.project == p && e.id == id)
            .any(|e| title(&e).ends_with(" to standard"))
    };
    let known = super::super::link::epic_known(new, p, epics);
    known && new != cur && (cur.is_empty() || (standing(cur) && !standing(new)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn brief(ans: Value) -> Result<Vec<String>, Fault> {
        plan_brief(&json!({}), &ans, false, "1230")
    }

    #[test]
    fn the_answer_is_the_first_object_inside_the_markers() {
        assert_eq!(
            answer("x\nINBOX-PLAN-START\n\"s\"\n{\"a\": 1}\n{\"b\": 2}\nINBOX-PLAN-END\n{}"),
            Some(json!({"a": 1}))
        );
        assert_eq!(
            answer("INBOX-PLAN-START\n{\"a\": 1}\nnot json\nINBOX-PLAN-END"),
            None
        );
        assert_eq!(answer("{\"a\": 1}"), None);
        assert_eq!((tail("a\nb\n\n", "x"), tail("", "x")), ("b", "x"));
    }

    #[test]
    fn a_brief_needs_a_goal_and_a_check_and_takes_the_models_refusal() {
        let ans = json!({"goal": "one kit", "ctx": ["c"], "approach": ["a\nb", "c", 3], "checks": ["it renders"]});
        let want = [
            "goal: one kit",
            "ctx: c",
            "approach: a",
            "approach: b",
            "approach: c",
            "check: it renders",
            "src: inbox-plan 1230",
        ];
        assert_eq!(brief(ans).unwrap(), want);
        assert_eq!(
            brief(json!({"refuse": "no fault named"})),
            Err(("needs info: no fault named".into(), true))
        );
        assert_eq!(
            brief(json!({"checks": ["x"]})),
            Err(("the plan had no goal".into(), false))
        );
        assert_eq!(
            brief(json!({"goal": "g", "checks": []})),
            Err(("the plan had no check".into(), false))
        );
        let row = json!({"details": ["goal: had", "check: had", "src: x"]});
        let got = plan_brief(&row, &json!({"out": ["o"]}), true, "1230").unwrap();
        assert_eq!(got, ["out: o"]);
    }

    #[test]
    fn an_l_plan_needs_a_split_of_rows_under_l() {
        let rows = |v: Value| split_rows(&json!({ "split": v }));
        let no_split = "the plan is size l with no split";
        assert!(split_fault("l", &rows(json!([])))
            .unwrap()
            .starts_with(no_split));
        assert!(split_fault("l", &rows(json!(["one"])))
            .unwrap()
            .starts_with(no_split));
        assert!(split_fault("l", &rows(json!([" ", {"row": ""}, "one"])))
            .unwrap()
            .starts_with(no_split));
        assert_eq!(
            split_fault("", &[]).unwrap(),
            "the plan names no size of s, m or l"
        );
        let big = rows(json!(["a #Size/L, b", "c"]));
        assert!(split_fault("l", &big)
            .unwrap()
            .starts_with("the plan's split has a size l row: a #Size/L, b ("));
        assert_eq!(
            split_fault(
                "l",
                &rows(json!(["a #size/l-ish", {"row": "b", "goal": "g", "check": "c\nd"}]))
            ),
            None
        );
        assert_eq!(
            rows(json!([{"row": "b", "goal": "g", "check": "c\nd"}])),
            ["b\x1fg\x1fc d"]
        );
        assert_eq!(split_fault("m", &[]), None);
        assert_eq!(rows(json!(["1", "2", "3", "4", "5", "6", "7"])).len(), 6);
    }

    #[test]
    fn a_keyed_red_keeps_its_words_and_a_model_row_loses_the_writers_tags() {
        let red = "#agent #from/fleet-bench fix(runner): nightly-sync is FAILED: 2026-12-12 why: conduct exit 1 #size/s #high #why/runtime-fault";
        let want = "fix(runner): nightly-sync is FAILED: 2026-12-12 why: conduct exit 1 #high #why/runtime-fault #agent #from/fleet-bench";
        assert_eq!(plan_words(&keyed_title(red).unwrap()), want);
        assert_eq!(keyed_title("a brand kit"), None);
        assert_eq!(
            plan_words("feat(brand): a brand kit #plan #GO #size/l #of/sc-9 #requested"),
            "feat(brand): a brand kit"
        );
        assert_eq!(plan_words(""), "");
    }

    fn epics() -> Vec<Epic> {
        let e = |id: &str, p: &str, t: &str| Epic {
            id: id.into(),
            project: p.into(),
            line: format!("{id}\t{p}\t{t}"),
        };
        vec![
            e("gm-1", "game", "epic(ui): menus"),
            e("gm-5", "game", "epic(ui): ui to standard"),
            e("gm-6", "game", "epic(ci): CI To Standard"),
            e("ap-1", "app", "epic(x): y"),
        ]
    }

    #[test]
    fn a_row_moves_onto_the_plans_epic_only_off_no_parent_or_a_standing_one() {
        let e = epics();
        for (cur, new) in [("", "gm-1"), ("", "gm-5"), ("gm-5", "gm-1")] {
            assert!(reparent("game", cur, new, &e), "{cur} -> {new}");
        }
        for (cur, new) in [
            ("gm-1", "gm-1"),
            ("gm-5", "gm-6"),
            ("gm-1", "gm-5"),
            ("gm-3", "gm-1"),
            ("", "gm-404"),
            ("", "ap-1"),
            ("gm-5", ""),
        ] {
            assert!(!reparent("game", cur, new, &e), "{cur} -> {new}");
        }
        assert!(!reparent("game", "", "gm-1", &[]));
        let board = json!({"rows": [{"id": "gm-3", "project": "game", "state": "open"}]});
        assert_eq!(
            plan_parent("game", "x #of/gm-3", &json!({"epic": "gm-1"}), &board, &e),
            "gm-3"
        );
        assert_eq!(
            plan_parent("game", "x #of/gm-9", &json!({"epic": "gm-1"}), &board, &e),
            "gm-1"
        );
        assert_eq!(plan_parent("game", "x", &json!({}), &board, &e), "");
    }
}
