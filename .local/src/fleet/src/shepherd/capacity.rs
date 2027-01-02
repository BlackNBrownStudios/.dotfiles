//! A starved pool whose demand is over its matching slots' capacity, once it goes to the human:
//! one runner-capacity row on the home-config board, recorded on the finding as `filed-row`, so
//! `fleet-bench loop` reads an act, not pages alone (ar-11977: pool macos waited 4h23m on its one
//! slot, DARK). `fleet-sessions escalate` runs it after the page it records.

use super::sys;
use fleet_base::json::Value;
use fleet_store::board_keys::{NOTES_ADD_OUTBOX, NOTES_ADD_TWIN};
use std::path::Path;

/// The board that owns runner capacity: the runners and their scale sets live in home-config.
const BOARD: &str = "home-config"; // mechanism: the repo that defines the runners
/// The writer `notes` vouches for by its parent's name (`--origin` of an automated add).
const ORIGIN: &str = "fleet-sessions"; // mechanism: this binary's name

/// The row a finding files: its title and cause and its detail lines.
struct Row {
    title: String,
    cause: String,
    details: Vec<String>,
}

/// The runner-capacity row of `f`, an open finding: only a human-class starved pool whose demand
/// is over its matching slots' capacity (bench findings.rs `over_matching`) files one.
fn row_of(f: &Value) -> Option<Row> {
    let pool = f.at("scope").as_str()?.strip_prefix("pool:")?;
    if f.at("rule").as_str() != Some("starved")
        || f.at("decision_class").as_str() != Some("human")
        || f.at("over_capacity") != &Value::Bool(true)
    {
        return None;
    }
    let n = f.at("evidence").at("numbers");
    let labels = n.at("labels").as_str().unwrap_or(pool);
    let repos: Vec<String> = f.at("repos").items().iter().map(Value::text).collect();
    let repos = if repos.is_empty() {
        "unread".to_string()
    } else {
        repos.join(", ")
    };
    Some(Row {
        title: format!(
            "fix(ci): pool {pool} needs runners with labels {labels}: its demand is over the matching slots' capacity #size/s"
        ),
        cause: format!("runner-capacity-{pool}"),
        details: vec![
            format!("{}: {}", f.at("fact").text(), f.at("conclusion").text()),
            format!(
                "{} busy of {} matching slots on {} runners, {} jobs waiting, from {repos}",
                n.at("busy").text(),
                n.at("slots").text(),
                n.at("runners").text(),
                n.at("waiting").text()
            ),
            "Add runners with those labels or slots on the hosts that carry them; a fix that waits on hardware says so here. Filed by fleet-sessions escalate (ar-11977).".into(),
        ],
    })
}

/// `notes ptask add` filed the row, sent it to the outbox, or found the open row with its cause:
/// a row answers the finding in each.
fn answered(rc: i32) -> bool {
    matches!(rc, 0 | NOTES_ADD_TWIN | NOTES_ADD_OUTBOX)
}

/// File the runner-capacity row of the open finding `fact` names, when it is one, and record it
/// in `bench` as `filed-row`. The page is out by then, so a row not filed is the error returned,
/// for the escalation to exit 1 on: with no `filed-row` the episode stays DARK in `fleet-bench
/// loop`, which `loop_dark` counts, so nothing hides a lost row.
pub fn file_row(fact: &str, bench: &Path, now: i64) -> Result<(), String> {
    let (open, _) = crate::bench_store::findings::open_now()
        .map_err(|e| format!("runner-capacity row for {fact}: findings unread: {e}"))?;
    let Some(r) = open
        .iter()
        .filter(|f| f.at("fact").as_str() == Some(fact))
        .find_map(row_of)
    else {
        return Ok(());
    };
    let mut w = vec![
        "notes",
        "ptask",
        BOARD,
        "--owner",
        "agent",
        "add",
        "--origin",
        ORIGIN,
        "--cause",
        r.cause.as_str(),
        "--why",
        "runtime-fault",
    ];
    for d in &r.details {
        w.extend(["--detail", d.as_str()]);
    }
    w.extend(["--", r.title.as_str()]);
    let out = sys::run_both(sys::cmd(&w));
    if !answered(out.rc) {
        return Err(format!(
            "runner-capacity row for {fact} not filed (notes exit {}): {}",
            out.rc, out.out
        ));
    }
    crate::bench_store::respond_in(bench, now, fact, "shepherd", "filed-row", &r.title).map_err(
        |e| format!("runner-capacity row for {fact} filed, its response not recorded: {e}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_store::board_keys::NOTES_ADD_GATED;

    fn finding(class: &str, over: bool) -> Value {
        fleet_base::json::parse(&format!(
            r#"{{"rule":"starved","scope":"pool:macos","decision_class":"{class}","evidence":{{"numbers":{{"waiting":5,"busy":1,"slots":1,"labels":"macos,self-hosted,unity-mac","runners":1}}}},"conclusion":"demand is over the matching slots' capacity","repos":["unity-core-playground"],"over_capacity":{over},"fact":"starved pool:macos @1798528806"}}"#
        ))
        .unwrap()
    }

    #[test]
    fn only_a_human_starved_pool_over_its_matching_slots_files_a_row() {
        let r = row_of(&finding("human", true)).expect("a row");
        assert_eq!(r.cause, "runner-capacity-macos");
        assert_eq!(r.title, "fix(ci): pool macos needs runners with labels macos,self-hosted,unity-mac: its demand is over the matching slots' capacity #size/s");
        assert_eq!(
            r.details[1],
            "1 busy of 1 matching slots on 1 runners, 5 jobs waiting, from unity-core-playground"
        );
        assert!(
            row_of(&finding("shepherd", true)).is_none(),
            "not the human's yet"
        );
        assert!(
            row_of(&finding("human", false)).is_none(),
            "something else binds"
        );
    }

    #[test]
    fn a_filed_an_outboxed_or_a_twin_row_answers_and_a_refusal_does_not() {
        assert!(answered(0) && answered(NOTES_ADD_TWIN) && answered(NOTES_ADD_OUTBOX));
        assert!(!answered(1) && !answered(NOTES_ADD_GATED) && !answered(127));
    }
}
