use super::*;
use crate::test_util::{write, Scratch};

const NOW: i64 = 1_800_000_000;

/// Stores under a scratch dir; `outcomes` and `registry` are the lines of one file each.
fn stores(name: &str, outcomes: &[&str], registry: &[&str]) -> (Scratch, Stores) {
    let s = Scratch::new(name);
    let of = |dir: &str| s.0.join(dir);
    write(&of("out/p/2027-01.jsonl"), &outcomes.join("\n"));
    write(&of("reg/p/sessions.jsonl"), &registry.join("\n"));
    let stores = Stores {
        outcomes: of("out"),
        sessions: of("reg"),
        now: NOW,
    };
    (s, stores)
}

fn ask(s: &Stores, words: &str) -> Result<String, Refused> {
    let args: Vec<String> = words.split(' ').map(str::to_string).collect();
    reader(&args[0]).unwrap()(s, &args[1..])
}

/// The session ids of the JSON lines a reader answered with.
fn ids(answer: &str) -> Vec<String> {
    let id = |l| json::parse(l).unwrap().at("session_id").text();
    answer.lines().map(id).collect()
}

#[test]
fn the_newest_row_is_the_last_observed_then_the_last_updated_then_the_later_line() {
    let row = |observed: &str, updated: &str, n: u8| {
        format!(
            r#"{{"session_id":"s","observed":"{observed}","updated":"{updated}","updated_epoch":{NOW},"runner":false,"title":"{n}"}}"#
        )
    };
    for (rows, wins) in [
        ([row("2", "1", 1), row("1", "9", 2)], "1"),
        ([row("2", "1", 1), row("2", "2", 2)], "2"),
        ([row("2", "3", 1), row("2", "2", 2)], "1"),
        ([row("2", "2", 1), row("2", "2", 2)], "2"),
    ] {
        let (_d, s) = stores("so-newest", &[&rows[0], &rows[1]], &[]);
        let got = newest::since(&s.outcomes, NOW, Default::default()).unwrap();
        assert_eq!(got["s"].at("title").text(), wins, "{rows:?}");
    }
}

#[test]
fn a_window_reads_every_row_of_the_sessions_in_it() {
    // `back` was updated in the window, then observed again with an older update: its newest row is
    // the old one, so it is out of the window though a line of it is in.
    let (_d, s) = stores(
        "so-window",
        &[
            r#"{"session_id":"back","observed":"1","updated_epoch":1800000000,"runner":false,"uses":{"skills":{"k":1}}}"#,
            r#"{"session_id":"back","observed":"2","updated_epoch":1,"uses":{"skills":{"k":1}}}"#,
            r#"{"session_id":"in","observed":"1","updated_epoch":1800000000,"uses":{"skills":{"k":1}}}"#,
            r#"{"session_id":"old","observed":"1","updated_epoch":1,"uses":{"skills":{"k":1}}}"#,
            r#"{"observed":"1","updated_epoch":1800000000,"uses":{"skills":{"k":1}}}"#,
        ],
        &[],
    );
    assert_eq!(ids(&ask(&s, "ran --days 1").unwrap()), ["in"]);
}

#[test]
fn only_a_line_a_read_needs_must_be_json() {
    let good = r#"{"session_id":"aa","observed":"1","updated_epoch":1800000000,"prs":[]}"#;
    let (_d, s) = stores(
        "so-bad",
        &[good, r#"{"session_id":"bb","updated_epoch":1800000000,"#],
        &[],
    );
    assert!(ask(&s, "card aa").is_ok());
    for words in ["card bb", "ended", "worst", "ran"] {
        let r = ask(&s, words).unwrap_err();
        assert_eq!(r.code, 1, "{words}");
        assert!(
            r.text.ends_with("2027-01.jsonl: line 2: not JSON"),
            "{}",
            r.text
        );
    }
}

#[test]
fn a_card_is_found_for_every_harnesss_id() {
    let row =
        |id: &str| format!(r#"{{"session_id":"{id}","observed":"1","updated_epoch":1800000000}}"#);
    let ids = ["ses_eval1797559834949160756", "agy_1797803435238799570"];
    let (_d, s) = stores("so-ids", &[&row(ids[0]), &row(ids[1])], &[]);
    for id in ids {
        assert!(ask(&s, &format!("card {id}")).is_ok(), "{id}");
    }
}

#[test]
fn a_store_not_written_yet_answers_with_nothing() {
    let d = Scratch::new("so-none");
    let s = Stores {
        outcomes: d.0.join("out"),
        sessions: d.0.join("reg"),
        now: NOW,
    };
    assert_eq!(ask(&s, "ended").unwrap(), "");
    assert_eq!(ask(&s, "ran").unwrap(), "");
    assert_eq!(
        ask(&s, "worst").unwrap(),
        "_(no session with friction in the last 7 days)_"
    );
    assert_eq!(ask(&s, "worst --json").unwrap(), "");
    assert_eq!(ask(&s, "card a").unwrap_err().code, 1);
}

#[test]
fn a_flag_without_its_number_is_refused_and_so_is_an_unknown_one() {
    let (_d, s) = stores("so-args", &[], &[]);
    for words in [
        "worst --days",
        "worst --days x",
        "worst -n 1.5",
        "worst --project",
        "worst --by",
        "worst --by tool",
        "worst extra",
        "ran -n",
        "ran --json",
        "ended --days -1",
        "ended --nope",
        "card --nope",
        "card --json",
    ] {
        assert_eq!(ask(&s, words).unwrap_err().code, 2, "{words}");
    }
}

#[test]
fn friction_and_why_add_up_and_the_bash_push_sums_the_same_terms() {
    let row = json::parse(
        r#"{"reverted_7d":1,"prs_closed_unmerged":2,"corrections":{"lessons_written":1,"interrupts":3},"hard_errors":{"denied":0,"tool_errors":9},"delivery":{"merged":{"ci_reds":1}}}"#,
    )
    .unwrap();
    let r = friction::scored(row);
    assert_eq!(r.at("friction").f(), 15.0);
    assert_eq!(
        r.at("why").text(),
        "5 x 1 reverted + 2 x 2 closed unmerged + 2 x 1 lessons written + 3 interrupts + 1 CI reds before merge"
    );
    assert_eq!(friction::scored(Value::obj(vec![])).at("why").text(), "");

    let lib = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/session-outcomes.sh");
    let bash = std::fs::read_to_string(lib).unwrap();
    let sum = bash.split_once("def friction:").unwrap().1;
    let sum = sum.split_once(';').unwrap().0;
    let mine: Vec<String> = friction::TERMS
        .iter()
        .map(|(w, path, _)| format!("{} * (.{} // 0)", json::num(*w), path.join(".")))
        .collect();
    let theirs: Vec<&str> = sum.split('+').map(str::trim).collect();
    assert_eq!(theirs, mine);
}

#[test]
fn worst_ranks_friction_then_cost_and_names_by_calls() {
    let (_d, s) = stores(
        "so-worst",
        &[
            r#"{"session_id":"cheap","project":"p","title":"a|b\nc","observed":"1","updated_epoch":1800000000,"reverted_7d":1,"cost_usd":1,"guards":{"g":2}}"#,
            r#"{"session_id":"dear-long-id","project":"p","projects":["q"],"title":"d","observed":"1","updated_epoch":1800000000,"reverted_7d":1,"cost_usd":2.5,"activity":{"test_runs":3,"edit_calls":1,"tokens":200,"tokens_after_last_edit":50},"guards":{"g":1,"h":3}}"#,
            r#"{"session_id":"calm","project":"p","observed":"1","updated_epoch":1800000000,"guards":{"g":1}}"#,
        ],
        &[],
    );
    let table = ask(&s, "worst").unwrap();
    assert_eq!(
        table.lines().skip(2).collect::<Vec<_>>(),
        [
            "| 5 | `dear-lon` | p | d | 5 x 1 reverted | $2.50 | 3 | - | 25% |",
            "| 5 | `cheap` | p | a b c | 5 x 1 reverted | $1.00 | - | - | - |",
        ]
    );
    let q = ask(&s, "worst --project q --json").unwrap();
    assert_eq!(ids(&q), ["dear-long-id"]);
    assert_eq!(
        ids(&ask(&s, "worst -n 1 --json").unwrap()),
        ["dear-long-id"]
    );
    assert_eq!(
        ask(&s, "worst --by hook --json").unwrap(),
        [
            r#"{"name":"g","calls":4,"sessions":3,"projects":1,"friction_sessions":2,"mean_session_cost":1.75}"#,
            r#"{"name":"h","calls":3,"sessions":1,"projects":1,"friction_sessions":1,"mean_session_cost":2.5}"#,
        ]
        .join("\n")
    );
}

#[test]
fn ended_joins_the_registry_to_its_outcome_and_leaves_headless_runs_out() {
    let d = Scratch::new("so-transcripts");
    let transcript = |dir: &str, lines: &str| {
        let f = d.0.join(dir).join("t.jsonl");
        write(&f, lines);
        f.display().to_string()
    };
    let sdk = transcript(
        "sdk",
        "{\"type\":\"x\"}\n{\"entrypoint\": \"sdk-cli\"}\n{\"entrypoint\":\"cli\"}\n",
    );
    let typed = transcript(
        ".claude-work/projects/x",
        "{\"entrypoint\":\"cli\"}\n{\"entrypoint\":\"sdk-cli\"}\n",
    );
    let stop = |id: &str, at: i64, more: &str| {
        format!(r#"{{"session_id":"{id}","project":"p","updated":{at}{more}}}"#)
    };
    let registry = [
        stop("typed", NOW - 9, r#","title":"first""#),
        stop(
            "typed",
            NOW - 5,
            &format!(r#","first_prompt":"hi","transcript":"{typed}""#),
        ),
        stop("sdk", NOW - 4, &format!(r#","transcript":"{sdk}""#)),
        stop("filed", NOW - 3, ""),
        stop("before", NOW - 2 * DAY, ""),
        "not json".to_string(),
    ];
    let registry: Vec<&str> = registry.iter().map(String::as_str).collect();
    let (_s, s) = stores(
        "so-ended",
        &[
            r#"{"session_id":"typed","project":"p","observed":"1","updated_epoch":1,"harness":"claude","account":"claude","cost_usd":2,"prs_merged":1,"prs_open":0}"#,
            r#"{"session_id":"filed","project":"_runner","observed":"1","updated_epoch":1800000000}"#,
            r#"{"session_id":"codex","project":"p","observed":"1","updated_epoch":1799999999,"title":"t","harness":"codex"}"#,
            r#"{"session_id":"before","project":"p","observed":"1","updated_epoch":1}"#,
        ],
        &registry,
    );
    assert_eq!(
        ask(&s, "ended").unwrap(),
        [
            r#"{"session_id":"codex","project":"p","title":"t","harness":"codex","account":null,"cost_usd":null,"updated_epoch":1799999999,"prs_merged":null,"prs_open":null}"#,
            r#"{"session_id":"typed","project":"p","title":"hi","harness":"claude","account":"claude-work","cost_usd":2,"updated_epoch":1799999995,"prs_merged":1,"prs_open":0}"#,
        ]
        .join("\n")
    );
}

#[test]
fn a_card_of_a_row_with_little_in_it_says_so_and_never_fails() {
    // A Codex row: the bench counted its nudges but timed no stage, which failed the bash card.
    let (_d, s) = stores(
        "so-card",
        &[
            r#"{"session_id":"0a1b2c3d-1","project":"p","title":"x\ny","observed":"1","updated":"2027-01-15T08:00:00Z","updated_epoch":1800000000,"delivery":{"nudges":1},"prs":null}"#,
            r#"{"session_id":"0a1b2c3d-2","project":"q","title":"z","observed":"1","updated":"2027-01-15T08:00:00Z","duration_s":3900,"cost_usd":3.456,"tokens_total":1250000,"cost_by_model":{"m":1,"n":2},"prs":[{"number":1},{"number":2},{"number":3},{"number":4},{"number":5},{"number":6},{"number":7}],"prs_merged":7,"prs_open":0,"prs_closed_unmerged":0,"reverted_7d":0,"uses":{"skills":{"a":1,"b":2},"slash":{}}}"#,
        ],
        &[],
    );
    assert_eq!(
        ask(&s, "card 0a1b2c3d-1").unwrap(),
        "x y (0a1b2c3d), p, updated 2027-01-15 08:00: - wall, friction 1, -, PRs unknown
  Time      -
  Stages    -; phases ticked 0; nudges 1, escalations 0; peak context -
  Cost      -; account -; - tokens
  Delivery  unknown (no transcript)
  Friction  1 = 1 nudges
  Activity  no transcript
  Uses      -"
    );
    assert_eq!(
        ask(&s, "card 0a1b2c3d-2").unwrap(),
        "z (0a1b2c3d), q, updated 2027-01-15 08:00: 1h05m wall, friction 0, $3.46, 7 of 7 PRs merged
  Time      -
  Stages    never sampled by fleet-bench
  Cost      $3.46: n $2.00, m $1.00; account -; 1.2M tokens
  Delivery  7 merged, 0 open, 0 closed unmerged, 0 reverted (#1 #2 #3 #4 #5 #6 +1 more)
  Friction  0
  Activity  no transcript
  Uses      skills: b 2, a 1"
    );
    let several = ask(&s, "card 0a1b").unwrap_err();
    assert_eq!(several.code, 2);
    assert_eq!(
        several.text,
        "session-outcomes card: 0a1b names 2 sessions:\n  0a1b2c3d-1  p  x\ny\n  0a1b2c3d-2  q  z"
    );
    // hub-core tells this answer from a failure by its words (session_page.rs NO_ROW).
    let none = ask(&s, "card 0a1b.*").unwrap_err();
    assert_eq!(
        (none.code, none.text.as_str()),
        (1, "session-outcomes card: no outcome row for 0a1b.*")
    );
}
