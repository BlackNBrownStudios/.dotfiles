//! The picks (P228 of the port plan): which open board rows a session may take, by the verdicts in
//! force and the row tests, and which rows the judge has yet to read.
//!
//! Its `fleet-dispatch store` ops (the bash wrappers are fill.sh's):
//! picks --room N   stdin candidate JSON lines; the day rows a session may take, one an area, at most N, in rank order
//! day-ranked       stdin `gates GS GS idle GS candidates`; one JSON array of every candidate picks may take and every tier-3 row, in rank order before the one-row-an-area cut; exit 1 when a read failed, with what the other reads gave
//! day-picks        stdin `gates GS GS idle`; every open row a session may take, one an area, in rank order; exit 1 when a read failed
//! unjudged         stdin `gates GS GS idle`; the open rows no verdict covers, once each, a row both modes list as its tier-3 copy; exit 1 when a read failed

use super::candidates::{self, Input, Mode};
use super::op::{int, lines, Ops};
use super::rank::{rank_fields, Regs, Today};
use super::suggest::{by_row, rank, row_id, word, Facts};
use crate::call::{emit, Call};
use crate::json::{self, Value};
use crate::var;
use std::cell::OnceCell;

pub(super) const OPS: &Ops = &[
    ("picks", &["--room"], 0, |c| {
        let room = usize::try_from(int(c, "--room")?).unwrap_or(0);
        let rows = json::slurp(&c.stdin_text()?, "picks")?;
        if room == 0 {
            return Ok(0);
        }
        let rows = rows.into_iter().map(|r| (Mode::Open, r)).collect();
        let (rc, ranked) = ready(rows)?;
        print(rc, one_an_area(ranked).into_iter().take(room))
    }),
    ("day-ranked", &[], 0, |c| {
        let text = c.stdin_text()?;
        let input = Input::parse(&text);
        let given = json::slurp(input.rest, "day-ranked")?;
        let (rc, ranked) = day_ranked(input, given)?;
        emit(Value::Arr(ranked).to_json());
        Ok(rc)
    }),
    ("day-picks", &[], 0, |c| {
        let text = c.stdin_text()?;
        let (walked, rows) =
            Input::parse(&text).walk(&[Mode::T3, Mode::Open], false, false, OnceCell::new())?;
        let (rc, ranked) = ready(rows)?;
        print(walked.max(rc), one_an_area(ranked).into_iter())
    }),
    ("unjudged", &[], 0, unjudged),
];

/// Every row of `given` picks may take and every tier-3 row, in rank order before the
/// one-row-an-area cut, so the first of an area is the one day-picks starts; exit 1 when a read failed.
pub(super) fn day_ranked(input: Input, given: Vec<Value>) -> Result<(i32, Vec<Value>), String> {
    let (walked, mut rows) = input.walk(&[Mode::T3], false, false, OnceCell::new())?;
    rows.extend(given.into_iter().map(|r| (Mode::Open, r)));
    let (rc, ranked) = ready(rows)?;
    Ok((i32::from(walked != 0 || rc != 0), ranked))
}

fn print(rc: i32, rows: impl Iterator<Item = Value>) -> Result<i32, String> {
    lines(rows.map(|r| r.to_json()).collect())?;
    Ok(i32::from(rc != 0))
}

/// A gated row is never judged: its gates cleared, so it is committed work. The tier-3 copy lets
/// the judge dispatch a row at any tier the gate allows.
fn unjudged(c: &Call) -> Result<i32, String> {
    let (rc, rows) = unjudged_rows(&c.stdin_text()?)?;
    print(rc, rows.into_iter())
}

/// The open rows no verdict covers over a walk's stdin, and the exit of a read that failed
/// (`unjudged`, which starved reads in process).
pub(super) fn unjudged_rows(text: &str) -> Result<(i32, Vec<Value>), String> {
    let Ok(judged) = candidates::judged_keys() else {
        return Ok((1, Vec::new()));
    };
    let input = Input::parse(text).holding(judged);
    let (rc, rows) = input.walk(&[Mode::T3, Mode::Open], true, false, OnceCell::new())?;
    Ok((rc, once_each(rows)))
}

/// The rows a pass would pick off the board over a walk's stdin, at most `room`, as `all_open`
/// then `picks --room` list them: no verdict holds a row out of the walk. Err when a read failed.
pub(super) fn open_picks(text: &str, room: usize) -> Result<Vec<Value>, String> {
    let (rc, rows) =
        Input::parse(text).walk(&[Mode::Open], false, false, OnceCell::from(Vec::new()))?;
    if rc != 0 {
        return Err("the open rows could not be read".into());
    }
    let (rc, ranked) = ready(rows)?;
    if rc != 0 {
        return Err("the verdicts could not be read".into());
    }
    Ok(one_an_area(ranked).into_iter().take(room).collect())
}

fn once_each(rows: Vec<(Mode, Value)>) -> Vec<Value> {
    let (t3, open): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .filter(|(_, r)| !r.at("gated").truthy())
        .partition(|(m, _)| *m == Mode::T3);
    let rows = t3.into_iter().chain(open).map(|(_, r)| r).collect();
    firsts(rows, |r| r.fields(&["project", "owner", "key"]))
}

/// The rows of `rows` a session may take, each with its area, in rank order, and the exit of a read
/// that failed.
fn ready(rows: Vec<(Mode, Value)>) -> Result<(i32, Vec<Value>), String> {
    if rows.is_empty() {
        return Ok((0, rank(Vec::new())));
    }
    let max = candidates::number("UNATTENDED_TIER_CEILING")?;
    let (facts, verdicts) = match Facts::load(rows.iter().map(|(_, r)| r)) {
        Ok(read) => read,
        Err(rc) => return Ok((rc, Vec::new())),
    };
    let today = var("DISPATCH_TODAY");
    let (today, regs) = (Today::new(&today)?, Regs::new());
    let by = by_row(&verdicts);
    let taken = rows.into_iter().filter_map(|(mode, mut c)| {
        let d = by.get(&row_id(&c)).copied();
        if !takes(&facts, mode, &c, d, max) {
            return None;
        }
        c.put(
            "area",
            Value::Str(facts.area(&c, d.unwrap_or(&Value::Null))),
        );
        if mode == Mode::T3 {
            let order = Value::Num(-c.at("order").f());
            let t3rank = vec![c.at("rank").clone(), c.at("prio").clone(), order];
            c.put("worker", Value::Str("tier3".into()));
            c.put("t3rank", Value::Arr(t3rank));
            rank_fields(&mut c, &today, &regs);
        }
        Some((mode, c))
    });
    // An equal rank keeps the day rows ahead of the tier-3 ones.
    let (day, t3): (Vec<_>, Vec<_>) = taken.partition(|(m, _)| *m == Mode::Open);
    let rows = day.into_iter().chain(t3).map(|(_, r)| r).collect();
    Ok((0, rank(rows)))
}

/// Whether a session may take row `c` under its verdict `d`. A row triage queues is triage's. A
/// `gated` row is committed work, asked for no verdict or size. A day row wants a dispatch of its
/// current text at no higher a tier than the row's; a tier-3 row one the judge read as tier 3, or
/// any on a row that is itself tier 3, which no day worker takes (ar-6987).
fn takes(facts: &Facts, mode: Mode, c: &Value, d: Option<&Value>, max: i64) -> bool {
    if facts.triage_queued(c) {
        return false;
    }
    let tier = c.at("tier").as_f64();
    let under = mode == Mode::T3 || tier.is_some_and(|t| t <= max as f64);
    if c.at("gated") == &Value::Bool(true) {
        return under && !d.is_some_and(|d| word(d, "verdict") == "failed" || unsigned(c, d));
    }
    let Some(d) = d else { return false };
    let size = match word(c, "row_size") {
        "" => word(d, "size"),
        own => own,
    };
    // A triage red the judge skipped as unclear reads as a dispatch (Facts::verdict): its watch
    // defines its done state, so its area and clear are not asked.
    let red = mode == Mode::Open && facts.is_red(c);
    let read_tier = d.at("tier").as_f64();
    let tiers = match mode {
        Mode::Open => matches!((read_tier, tier), (Some(d), Some(c)) if d <= c),
        Mode::T3 => {
            word(d, "verdict") == "dispatch"
                && (read_tier == Some(3.0) || c.at("row_tier").as_f64() == Some(3.0))
        }
    };
    under
        && tiers
        && facts.verdict(c, Some(d)) == "dispatch"
        && matches!(size, "S" | "M")
        && (red || d.at("clear") == &Value::Bool(true))
        && d.at("agent_only") == &Value::Bool(true)
        && d.at("area").as_str().is_some_and(|a| red || !a.is_empty())
}

/// A compliance skip of gated row `c` that no sign-off on it lifts. It holds whatever the text
/// since: the gate's tag changed the row's line, and a gated row is never judged again (ar-10537).
pub(super) fn unsigned(c: &Value, d: &Value) -> bool {
    word(d, "verdict") == "skip" && unsigned_rule(c, word(d, "rule"))
}

/// `unsigned` by the rule of a verdict known to be a skip.
pub(super) fn unsigned_rule(c: &Value, rule: &str) -> bool {
    rule == "compliance" && c.at("signed") != &Value::Bool(true)
}

/// The first row of each area of `ranked`, in rank order; a row with no area is its own.
fn one_an_area(ranked: Vec<Value>) -> Vec<Value> {
    rank(firsts(ranked, area_key))
}

/// The area a row holds: a free area runs one row at a time.
pub(super) fn area_key(r: &Value) -> Value {
    let area = match word(r, "area") {
        "" => Value::Str(format!("row:{}", r.at("key").text())),
        _ => r.at("area").clone(),
    };
    Value::Arr(vec![r.at("project").clone(), area])
}

fn firsts(rows: Vec<Value>, by: impl Fn(&Value) -> Value) -> Vec<Value> {
    let groups = json::group_by(rows, by);
    groups
        .into_iter()
        .filter_map(|g| g.into_iter().next())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Value {
        json::values(text).remove(0)
    }

    /// `base` with the fields of `more` over it.
    fn with(base: &str, more: &str) -> Value {
        let mut v = one(base);
        for (k, x) in one(more).entries() {
            v.put(k, x.clone());
        }
        v
    }

    const ROW: &str =
        r#"{"project":"p","owner":"agent","key":"k","text":"- [ ] fix(a): b","line":"s","tier":2}"#;
    const SAID: &str = r#"{"verdict":"dispatch","rule":"fits","line":"s","tier":1,"size":"S","area":"a","clear":true,"agent_only":true}"#;

    /// Whether the row and the verdict, each ROW and SAID with these fields changed, make a pick.
    fn taken(mode: Mode, row: &str, said: &str) -> bool {
        let facts = Facts::of(&["fits", "unclear", "compliance"], "board");
        takes(&facts, mode, &with(ROW, row), Some(&with(SAID, said)), 2)
    }

    #[test]
    fn a_day_pick_is_a_clear_small_agent_only_dispatch_at_no_higher_a_tier() {
        assert!(taken(Mode::Open, "{}", "{}"));
        assert!(taken(Mode::Open, "{}", r#"{"size":"M","tier":2}"#));
        for said in [
            r#"{"verdict":"skip"}"#,
            r#"{"verdict":"failed"}"#,
            r#"{"rule":"gone"}"#,
            r#"{"line":"old"}"#,
            r#"{"tier":3}"#,
            r#"{"tier":null}"#,
            r#"{"size":"L"}"#,
            r#"{"clear":false}"#,
            r#"{"agent_only":false}"#,
            r#"{"area":""}"#,
            r#"{"area":null}"#,
        ] {
            assert!(!taken(Mode::Open, "{}", said), "{said}");
        }
        // over the ceiling, whatever the verdict; the row's own size over the judge's
        assert!(!taken(Mode::Open, r#"{"tier":3}"#, "{}"));
        assert!(!taken(Mode::Open, r#"{"row_size":"L"}"#, "{}"));
        assert!(taken(Mode::Open, r#"{"row_size":"S"}"#, r#"{"size":"L"}"#));
        let facts = Facts::of(&["fits"], "board");
        assert!(!takes(&facts, Mode::Open, &one(ROW), None, 2));
    }

    #[test]
    fn a_tier_3_pick_was_read_as_tier_3_or_is_tier_3_itself() {
        assert!(taken(Mode::T3, r#"{"tier":3}"#, r#"{"tier":3}"#));
        assert!(!taken(Mode::T3, r#"{"tier":3}"#, "{}"));
        assert!(taken(Mode::T3, r#"{"tier":3,"row_tier":3}"#, "{}"));
        assert!(!taken(Mode::T3, r#"{"row_tier":3}"#, r#"{"clear":false}"#));
    }

    #[test]
    fn a_gated_row_needs_no_verdict_and_a_dead_session_or_an_unsigned_compliance_skip_holds_it() {
        let skip = r#"{"verdict":"skip","rule":"compliance","line":"old"}"#;
        for mode in [Mode::Open, Mode::T3] {
            let gated = r#"{"gated":true}"#;
            assert!(taken(
                mode,
                gated,
                r#"{"verdict":"skip","rule":"unclear","size":"L"}"#
            ));
            assert!(!taken(mode, gated, r#"{"verdict":"failed"}"#));
            assert!(!taken(mode, gated, skip));
            assert!(taken(mode, r#"{"gated":true,"signed":true}"#, skip));
            let facts = Facts::of(&[], "board");
            assert!(takes(&facts, mode, &with(ROW, gated), None, 2));
        }
        assert!(!taken(Mode::Open, r#"{"gated":true,"tier":3}"#, "{}"));
        assert!(taken(Mode::T3, r#"{"gated":true,"tier":3}"#, "{}"));
    }

    #[test]
    fn a_red_judged_unclear_picks_with_no_area_and_one_triage_queues_never_does() {
        let red = r#"{"text":"- [ ] check(alert): Disk h1 firing"}"#;
        let unclear = r#"{"verdict":"skip","rule":"unclear","clear":false,"area":""}"#;
        assert!(taken(Mode::Open, red, unclear));
        assert!(!taken(Mode::Open, "{}", unclear));
        // the tier-3 gate takes a dispatch alone
        let red3 = r#"{"text":"- [ ] check(alert): Disk h1 firing","tier":3,"row_tier":3}"#;
        assert!(!taken(Mode::T3, red3, unclear));
        let queued = r#"{"text":"- [ ] check(alert): Disk h1 firing","project":"board"}"#;
        assert!(!taken(Mode::Open, queued, "{}"));
        assert!(!taken(Mode::T3, queued, r#"{"tier":3}"#));
        // a hand-filed row that only looks like one carries no key, so its skip holds
        let bare = r#"{"text":"- [ ] check(alert): Disk firing"}"#;
        assert!(!taken(Mode::Open, bare, unclear));
    }

    fn keys(rows: &[Value]) -> Vec<&str> {
        rows.iter().map(|r| word(r, "key")).collect()
    }

    #[test]
    fn one_row_starts_on_an_area_and_a_row_with_none_is_its_own() {
        let ranked = rank(json::values(
            r#"{"project":"p","key":"late","area":"a","frank":2} {"project":"p","key":"first","area":"a","frank":1}
               {"project":"q","key":"other","area":"a","frank":3} {"project":"p","key":"x","area":"","frank":4}
               {"project":"p","key":"y","area":"","frank":5}"#,
        ));
        assert_eq!(keys(&one_an_area(ranked)), ["first", "other", "x", "y"]);
    }

    #[test]
    fn a_row_both_modes_list_goes_to_the_judge_once_as_its_tier_3_copy() {
        let row = |mode, key: &str, more: &str| {
            let key = format!(r#"{{"key":"{key}"}}"#);
            (mode, with(&with(ROW, &key).to_json(), more))
        };
        let rows = once_each(vec![
            row(Mode::Open, "both", "{}"),
            row(Mode::T3, "both", r#"{"tier":3}"#),
            row(Mode::Open, "day", "{}"),
            row(Mode::Open, "gated", r#"{"gated":true}"#),
        ]);
        assert_eq!(keys(&rows), ["both", "day"]);
        assert_eq!(rows[0].at("tier").as_f64(), Some(3.0));
    }
}
