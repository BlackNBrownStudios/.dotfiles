use super::*;
use serde_json::json;

/// Answers each command whose argv, joined, starts with a key; anything else fails, as a tool
/// that is not there does.
struct Fake(Vec<(&'static str, Result<String, String>)>);

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        let line = argv.join(" ");
        self.0
            .iter()
            .find(|(k, _)| line.starts_with(k))
            .map_or_else(|| Err(format!("{line}: not found")), |(_, r)| r.clone())
    }
}

const NOW: i64 = 1_798_600_000;

fn rows(rows: serde_json::Value) -> Result<String, String> {
    Ok(json!({"today": "2026-12-30", "rows": rows}).to_string())
}

fn open_row() -> serde_json::Value {
    json!({"profile": "p", "project": "agent-runtime", "owner": "agent", "state": "doing",
        "priority": "high", "id": "ar-7", "text": "fix(door): the door sticks #size/s", "size": "s",
        "tags": ["size/s"], "parent": "ar-1", "filed": "2026-12-29", "sheet": "agent/sheet.md",
        "line": 12, "raw": "x", "details": ["was: the door will not shut", "goal: it shuts"]})
}

/// Items as `agent-queue list --json` prints them: one works ar-7, one takes it, one is other work.
fn items() -> Result<String, String> {
    Ok([
        json!({"slug": "door-fix", "state": "running", "project": "agent-runtime",
            "row": "agent-runtime:ar-7", "task": "fix the door", "started": "2026-12-30T09:00",
            "pr": "o/r#12", "sessions": "s1 s2", "cost_usd": 1.5, "work_min": 30.0}),
        json!({"slug": "door-sweep", "state": "done", "project": "agent-runtime",
            "takes": "agent-runtime:ar-7", "task": "sweep doors", "outcome": "landed", "pr": "o/r#12"}),
        json!({"slug": "other", "state": "running", "project": "agent-runtime",
            "row": "agent-runtime:ar-70", "task": "other work"}),
    ]
    .iter()
    .map(|v| v.to_string() + "\n")
    .collect())
}

/// The intake record: the line captured from the outbox and filed as ar-7.
fn log() -> Result<String, String> {
    let ev = |ts: &str, json: &str| format!(r#"{{"ts":"2026-12-29T{ts}-08:00",{json}}}"#);
    Ok([
        ev("10:00:00", r##""action":"added","from":"outbox","text":"#agent #p:agent-runtime the door will not shut","key":"the door will not shut","by":"ar-1","stage":"intake""##),
        ev("10:00:30", r##""action":"moved","from":"outbox","to":"agent-runtime","text":"#agent the door will not shut","key":"the door will not shut","why":"#p: tag","by":"inbox-triage","stage":"intake""##),
        ev("10:00:31", r##""action":"filed","from":"agent-runtime","to":"agent-runtime","lane":"agent","text":"#agent the door will not shut","key":"the door will not shut","id":"ar-7","why":"model: a fault","by":"inbox-triage","stage":"intake""##),
    ]
    .join("\n"))
}

fn tools(row: serde_json::Value) -> Fake {
    Fake(vec![
        ("notes board --json --id ar-7", rows(json!([row]))),
        ("notes board --json --id ar-404", rows(json!([]))),
        ("agent-queue list", items()),
        ("notes log --days 7 --json", log()),
    ])
}

fn section<'a>(p: &'a TaskPage, title: &str) -> &'a [Part] {
    &p.sections.iter().find(|s| s.title == title).unwrap().parts
}

/// Each part of a section as `label: text`.
fn lines(p: &TaskPage, title: &str) -> Vec<String> {
    section(p, title)
        .iter()
        .map(|x| format!("{}: {}", x.label, x.text.full()))
        .collect()
}

fn href(p: &TaskPage, title: &str, label: &str) -> Vec<String> {
    section(p, title)
        .iter()
        .filter(|x| x.label == label)
        .filter_map(|x| x.link.as_ref().map(Link::href))
        .collect()
}

#[test]
fn an_open_row_reads_its_head_and_origin() {
    let p = read(&tools(open_row()), "ar-7", NOW);
    assert!(p.errors.is_empty(), "{:?}", p.errors);
    assert_eq!(p.id, "ar-7");
    assert_eq!(
        p.link.as_ref().map(Link::href).as_deref(),
        Some("#projects/rows/ar-7")
    );
    assert_eq!(
        (p.state.as_str(), p.since.as_deref(), p.needs.full()),
        ("doing", Some("2026-12-29"), "nothing")
    );
    let origin = lines(&p, "Origin");
    assert_eq!(
        origin[..2],
        ["Was: the door will not shut", "Filed: 2026-12-29"]
    );
    assert!(
        origin
            .iter()
            .any(|l| l.starts_with("Trace: ") && l.contains("captured from outbox")),
        "{origin:?}"
    );
}

#[test]
fn an_open_rows_row_work_cost_and_prs_link_their_records() {
    let p = read(&tools(open_row()), "ar-7", NOW);
    let row = lines(&p, "Row");
    for want in [
        "State: doing",
        "Priority: high",
        "Owner: agent",
        "Size: s",
        "Epic: ar-1",
    ] {
        assert!(row.iter().any(|l| l == want), "{want} in {row:?}");
    }
    assert!(row.contains(&"Sheet: agent/sheet.md:12".to_string()));
    assert!(
        row.contains(&"Details: goal: it shuts".to_string()),
        "was: is Origin's"
    );
    assert_eq!(href(&p, "Row", "Epic"), ["#projects/rows/ar-1"]);
    // The item whose row it is and the one whose `takes:` names it; other work is left out.
    assert_eq!(
        href(&p, "Work", "Item"),
        ["#flow/door-fix", "#flow/door-sweep"]
    );
    assert_eq!(
        href(&p, "Work", "Session"),
        [
            Link::to(Kind::Session, "s1").href(),
            Link::to(Kind::Session, "s2").href()
        ]
    );
    assert!(lines(&p, "Work")[0]
        .starts_with("Item: door-fix (running)  started 2026-12-30T09:00  30 min"));
    assert_eq!(
        lines(&p, "Cost"),
        ["Cost: $1.50 over 2 items, 2 sessions, 30 min of work (1 not priced yet)"]
    );
    // Two items name one PR: it is listed once, with its CI runs.
    assert_eq!(
        href(&p, "PRs, CI", "PR"),
        ["https://github.com/o/r/pull/12"]
    );
    assert_eq!(
        href(&p, "PRs, CI", "CI"),
        [Link::to(Kind::PrRuns, "o/r#12").href()]
    );
    assert_eq!(
        lines(&p, "Close"),
        ["Closed: open", "Outcome: door-sweep: landed"]
    );
}

#[test]
fn a_done_row_rolled_into_a_version_note_and_folded_into_another_still_has_its_page() {
    let mut row = open_row();
    let r = row.as_object_mut().unwrap();
    r.insert("state".into(), json!("done"));
    r.insert("closed".into(), json!("2026-12-20"));
    r.insert("marker".into(), json!("pr:o/r#9"));
    r.insert("prs".into(), json!(["o/r#9"]));
    r.insert("dup".into(), json!("ar-3"));
    r.insert("sheet".into(), json!("agent/versions/v0.1.0.md"));
    r["details"]
        .as_array_mut()
        .unwrap()
        .push(json!("was: it jams"));
    let p = read(&tools(row), "ar-7", NOW);
    assert_eq!(
        lines(&p, "Origin")[..2],
        ["Was: the door will not shut", "Was: it jams"],
        "a row triage reworded twice keeps both"
    );
    assert_eq!(
        (p.state.as_str(), p.since.as_deref()),
        ("done", Some("2026-12-20"))
    );
    let row = lines(&p, "Row");
    assert!(
        row.contains(
            &"Sheet: agent/versions/v0.1.0.md:12 (rolled into a version note)".to_string()
        ),
        "{row:?}"
    );
    assert_eq!(href(&p, "Row", "Folded into"), ["#projects/rows/ar-3"]);
    assert_eq!(lines(&p, "Close")[0], "Closed: 2026-12-20  pr:o/r#9");
    // The marker's PR comes first, then the items'.
    assert_eq!(
        href(&p, "PRs, CI", "PR"),
        [
            "https://github.com/o/r/pull/9",
            "https://github.com/o/r/pull/12"
        ]
    );
}

#[test]
fn an_id_no_row_has_says_so() {
    let mut t = tools(open_row());
    t.0[2].1 = Ok(String::new());
    let p = read(&t, "ar-404", NOW);
    assert_eq!(p.title.full(), "no row ar-404");
    assert_eq!(p.link, None);
    assert!(p.sections.is_empty());
    assert!(p.errors.is_empty(), "{:?}", p.errors);
}

#[test]
fn an_items_slug_opens_its_rows_page_and_one_with_no_row_its_own() {
    let mut t = tools(open_row());
    let item = |row: Option<&str>| {
        let mut v = json!({"slug": "door-fix", "state": "queued", "project": "agent-runtime",
            "task": "fix the door", "from": "human"});
        if let Some(r) = row {
            v["row"] = json!(r);
        }
        Ok(v.to_string())
    };
    t.0.insert(
        0,
        (
            "agent-queue show door-fix --json",
            item(Some("agent-runtime:ar-7")),
        ),
    );
    let p = read(&t, "door-fix", NOW);
    assert_eq!(p.id, "ar-7", "the surface shows the row's address");
    t.0[0].1 = item(None);
    let p = read(&t, "door-fix", NOW);
    assert_eq!(p.id, "door-fix");
    assert!(p.row.is_none());
    assert!(p.actions.is_empty());
    let wire = serde_json::to_value(&p).unwrap();
    assert!(wire["row"].is_null());
    assert_eq!(wire["actions"], json!([]));
    assert_eq!(
        p.link.as_ref().map(Link::href).as_deref(),
        Some("#flow/door-fix")
    );
    assert_eq!(p.state, "queued");
    assert_eq!(
        lines(&p, "Origin"),
        ["Queued: with no board row, from human"]
    );
    assert_eq!(lines(&p, "Cost"), ["Cost: not priced yet"]);
    assert_eq!(lines(&p, "PRs, CI"), ["PR: none"]);
}

#[test]
fn a_source_that_fails_says_so_and_the_rest_still_reads() {
    let mut t = tools(open_row());
    t.0[3].1 = Err("no notes".into());
    let p = read(&t, "ar-7", NOW);
    assert_eq!(p.errors.len(), 1, "{:?}", p.errors);
    assert!(p.errors[0].full().contains("notes log"));
    assert_eq!(
        lines(&p, "Origin").last().unwrap(),
        "Trace: not in the 7-day intake record"
    );
    assert_eq!(href(&p, "Work", "Item").len(), 2);

    let p = read(&Fake(vec![]), "ar-7", NOW);
    assert_eq!(
        p.title.full(),
        "row ar-7 could not be read",
        "a failed read is not a missing row"
    );
    assert_eq!(p.errors.len(), 2, "the row and the items: {:?}", p.errors);
    assert!(p.errors[0].full().contains("notes board"));
}

#[test]
fn an_old_row_reads_items_from_its_filing_day_and_a_very_old_one_says_where_it_cut() {
    let mut row = open_row();
    let old = queue::days_ago(30);
    row["filed"] = json!(old);
    assert_eq!(
        items_since(serde_json::from_value::<Row>(row.clone()).ok().as_ref()).day,
        old
    );
    row["filed"] = json!("2020-01-01");
    let s = items_since(serde_json::from_value::<Row>(row.clone()).ok().as_ref());
    let floor = (queue::days_ago(ITEMS_DAYS_MAX), true);
    assert_eq!((s.day, s.cut), floor);
    // A closed row with no filing or opening day reads the whole reach, not the last week.
    let r = row.as_object_mut().unwrap();
    r.remove("filed");
    r.insert("closed".into(), json!("2020-01-01"));
    let s = items_since(serde_json::from_value::<Row>(row).ok().as_ref());
    assert_eq!((s.day, s.cut), floor);
    let s = items_since(None);
    assert_eq!((s.day, s.cut), floor);
}

#[test]
fn a_batch_items_cost_says_it_is_shared() {
    let item: Item = serde_json::from_value(json!({"slug": "doors", "state": "done",
        "takes": "agent-runtime:ar-7 agent-runtime:ar-8", "task": "all doors", "cost_usd": 3.0}))
    .unwrap();
    assert_eq!(
        cost(&[item]).text.full(),
        "$3.00 over 1 items, 0 sessions, 1 shared with other rows"
    );
}

#[test]
fn the_page_carries_the_exact_write_target_and_the_boards_allowed_actions() {
    for state in ["open", "doing", "done"] {
        let mut value = open_row();
        value["state"] = json!(state);
        let runner = tools(value);
        let page = read(&runner, "ar-7", NOW);
        let row = tasks::row_by_id(&runner, None, "ar-7").unwrap().unwrap();
        assert_eq!(page.row.as_ref(), Some(&row));
        assert_eq!(page.actions, row.actions());
        let wire = serde_json::to_value(&page).unwrap();
        assert_eq!(wire["row"]["raw"], "x");
        assert_eq!(wire["row"]["profile"], "p");
        assert_eq!(wire["row"]["project"], "agent-runtime");
        assert_eq!(wire["row"]["owner"], "agent");
    }
    let page = read(&tools(open_row()), "ar-404", NOW);
    assert!(page.row.is_none());
    assert!(page.actions.is_empty());
}
