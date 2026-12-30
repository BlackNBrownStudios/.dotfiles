use super::*;

/// 2026-10-20T00:00:00Z.
const NOW: i64 = 1_792_454_400;

fn v(text: &str) -> Value {
    json::parse(text).unwrap()
}

fn credit(prs: &[(&str, &str)], repos: &[(&str, &str)]) -> Credit {
    let map = |of: &[(&str, &str)]| {
        let own = |(k, p): &(&str, &str)| (k.to_string(), p.to_string());
        of.iter().map(own).collect()
    };
    Credit {
        prs: map(prs),
        repos: map(repos),
    }
}

fn facts(index: &str, rework: &str) -> Facts {
    Facts::new(
        NOW,
        v(index),
        vec!["o/gone".into()],
        v(rework),
        credit(&[("o/r#1", "app")], &[]),
    )
}

const INDEX: &str = r#"{"o/r":{"1":{"state":"MERGED","merged_at":"2026-10-15T00:00:00Z","merge_oid":"c1","reverted":true},"2":{"state":"OPEN","merged_at":null,"merge_oid":null,"reverted":false}}}"#;

fn row(extra: &str) -> Value {
    v(&format!(
        r#"{{"session_id":"s","project":"p","updated":{NOW},"harness":"claude","rework_settled":true,"final":false{extra}}}"#
    ))
}

#[test]
fn a_line_counts_the_prs_of_the_transcript_and_of_the_other_records_once() {
    let f = facts(INDEX, "{}");
    let due = row(r#","prs":[{"repo":"o/r","number":1},{"repo":"o/gone","number":9}]"#);
    let m = v(
        r#"{"prs":[{"repo":"o/r","number":1},{"repo":"o/r","number":2},{"repo":"o/r","number":3}]}"#,
    );
    let line = f.line(&due, &m, &Value::Null).unwrap();
    let states: Vec<String> = line
        .at("prs")
        .items()
        .iter()
        .map(|p| p.at("state").text())
        .collect();
    assert_eq!(states, ["MERGED", "OPEN", "UNKNOWN"]);
    let counts = line.fields(&[
        "prs_merged",
        "prs_open",
        "prs_closed_unmerged",
        "reverted_7d",
    ]);
    assert_eq!(
        counts.to_json(),
        r#"{"prs_merged":1,"prs_open":1,"prs_closed_unmerged":0,"reverted_7d":1}"#
    );
    assert_eq!(line.at("projects").to_json(), r#"["app","p"]"#);
    // the merged PR's repo was not measured, so a later run reads it again
    assert_eq!(*line.at("rework_settled"), Value::Bool(false));
    assert_eq!(*line.at("rework"), Value::Null);
}

#[test]
fn a_session_with_nothing_to_count_in_has_null_counts_not_0() {
    let f = facts(INDEX, "{}");
    let bare = f.line(&row(""), &Value::Null, &Value::Null).unwrap();
    assert_eq!(*bare.at("prs_merged"), Value::Null);
    assert_eq!(*bare.at("prs"), Value::Null);
    assert_eq!(*bare.at("transcript"), Value::Bool(false));
    let read = f.line(&row(""), &v("{}"), &Value::Null).unwrap();
    assert_eq!(read.at("prs_merged").text(), "0");
}

#[test]
fn a_measured_pr_says_whether_a_fix_came_soon_and_whether_one_named_it() {
    let fixes = r#"{"o/r":{"c1":[{"fix":"f","subject":"fix: x","days":8.1,"named":true}]}}"#;
    let line = |rework: &str| {
        let due = row(r#","prs":[{"repo":"o/r","number":1}]"#);
        facts(INDEX, rework)
            .line(&due, &v("{}"), &Value::Null)
            .unwrap()
    };
    let late = line(fixes);
    assert_eq!(
        late.at("rework").to_json(),
        r#"{"measured":1,"candidate_7d":0,"verified_30d":1}"#
    );
    assert_eq!(
        late.at("prs").items()[0]
            .at("rework")
            .at("seen_days")
            .text(),
        "5"
    );
    assert_eq!(*late.at("rework_settled"), Value::Bool(true));
    let soon = line(&fixes.replace("8.1", "7").replace("true", "false"));
    assert_eq!(
        soon.at("rework").to_json(),
        r#"{"measured":1,"candidate_7d":1,"verified_30d":0}"#
    );
}

#[test]
fn a_runner_files_under_its_own_project_with_its_name_and_no_corrections() {
    let mut f = facts(INDEX, "{}");
    f.agents
        .insert("s".into(), v(r#"{"agent":"dream","cost_usd":0.75}"#));
    let m = |entry: &str| {
        v(&format!(
            r#"{{"entrypoint":"{entry}","corrections":{{"interrupts":1}}}}"#
        ))
    };
    let runner = f.line(&row(""), &m("sdk-cli"), &Value::Null).unwrap();
    assert_eq!(
        runner
            .fields(&["project", "runner", "agent", "corrections"])
            .to_json(),
        r#"{"project":"_runner","runner":true,"agent":"dream","corrections":null}"#
    );
    let person = f.line(&row(""), &m("cli"), &Value::Null).unwrap();
    assert_eq!(
        person
            .fields(&["project", "runner", "agent", "corrections"])
            .to_json(),
        r#"{"project":"p","runner":false,"agent":null,"corrections":{"interrupts":1}}"#
    );
    let spent = |due: &str, m: &Value| {
        let line = f.line(&row(due), m, &Value::Null).unwrap();
        line.fields(&["agent", "cost_usd", "cost_src"]).to_json()
    };
    let unpriced = r#"{"agent":"dream","cost_usd":0.75,"cost_src":"harness"}"#;
    assert_eq!(spent("", &m("sdk-cli")), unpriced);
    // its transcript gone, only its last row says it was headless
    assert_eq!(spent(r#","prior_agent":"dream""#, &Value::Null), unpriced);
    assert_eq!(
        spent(r#","cost_usd":2,"cost_src":"usage""#, &m("sdk-cli")),
        r#"{"agent":"dream","cost_usd":2,"cost_src":"usage"}"#
    );
}

#[test]
fn a_cloud_session_takes_the_project_most_of_its_attributed_prs_name() {
    let of = |prs: &[(&str, &str)], numbers: &[u32]| {
        let credit = credit(prs, &[("o/r", "platform")]);
        let f = Facts::new(NOW, v("{}"), vec![], v("{}"), credit);
        let claims: Vec<String> = numbers
            .iter()
            .map(|n| format!(r#"{{"repo":"o/r","number":{n}}}"#))
            .collect();
        let mut due = row(&format!(r#","prs":[{}]"#, claims.join(",")));
        due.put("harness", text("claude-cloud"));
        f.line(&due, &Value::Null, &Value::Null)
            .unwrap()
            .at("project")
            .text()
    };
    // two PRs with no credit of their own count for the repo's project, behind one that has it
    assert_eq!(of(&[("o/r#1", "app")], &[1, 2, 3]), "app");
    assert_eq!(of(&[], &[2, 3]), "platform");
    assert_eq!(of(&[], &[]), UNSCOPED);
}

#[test]
fn the_account_is_the_rows_or_the_config_dir_its_transcript_sits_in() {
    let f = facts("{}", "{}");
    let at = r#","transcript":"/home/u/.claude-max4/projects/x/s.jsonl""#;
    assert_eq!(f.account(&row(at)).text(), "claude-max4");
    assert_eq!(
        f.account(&row(&format!(r#"{at},"account":"own""#))).text(),
        "own"
    );
    assert_eq!(f.account(&row("")), Value::Null);
}

#[test]
fn a_row_with_no_time_fails_the_run_by_name() {
    let f = facts("{}", "{}");
    let got = f.line(&v(r#"{"session_id":"s"}"#), &Value::Null, &Value::Null);
    assert_eq!(got.unwrap_err(), "could not build the line for s");
}

#[test]
fn a_claude_line_takes_its_transcripts_effort_and_a_rows_own_wins() {
    let f = facts(INDEX, "{}");
    let m = v(r#"{"effort":"medium","effort_mixed":true}"#);
    let fields = |l: &Value| l.fields(&["effort", "effort_mixed"]).to_json();
    let claude = f.line(&row(""), &m, &Value::Null).unwrap();
    assert_eq!(
        fields(&claude),
        r#"{"effort":"medium","effort_mixed":true}"#
    );
    let codex = f
        .line(&row(r#","effort":"high""#), &Value::Null, &Value::Null)
        .unwrap();
    assert_eq!(fields(&codex), r#"{"effort":"high","effort_mixed":null}"#);
}
