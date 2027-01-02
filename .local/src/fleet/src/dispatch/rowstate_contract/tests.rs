//! Tests of the Board contract: the state, owner and move each row reads.

use super::*;
use fleet_base::json::field;

/// `key state live move` of each row, in the report's order.
fn read(facts: &Facts, rows: &str) -> Vec<String> {
    let board = json::parse(&format!(r#"{{"rows":[{rows}],"open_of":{{"gm-9":2}}}}"#)).unwrap();
    let report = Contract::new(facts, &board).report();
    let rows = report.at("rows").items().iter();
    rows.map(|r| {
        let of = |k| json::field(r, k);
        let (key, state, live) = (of("key"), of("state"), r.at("live").truthy());
        format!("{key} {state} {live} {}", of("move"))
    })
    .collect()
}

fn row(id: &str, more: &str) -> String {
    format!(
        r#"{{"owner":"agent","state":"open","profile":"bnb","project":"game","id":"{id}","type":"fix","raw":"- [ ] fix(game): x <!-- id:{id} -->"{more}}}"#
    )
}

/// Facts under which dispatch lists each of `ids` and `gates` are the gates of the pass.
fn facts(ids: &[&str], gates: &[[&str; 3]]) -> Facts {
    let line = |g: &[&str; 3]| format!("{}\x1f\x1f\n", g.join("\x1f"));
    let gates: String = gates.iter().map(line).collect();
    let listed = |id: &&str| (("game".to_string(), id.to_string()), Value::obj(vec![]));
    Facts {
        candidates: ids.iter().map(listed).collect(),
        gates: Gates::parse(&format!("\x1e{gates}")),
        profiles: vec!["bnb".into()],
        plan_rules: vec!["split".into()],
        human_rules: vec!["auth".into(), "compliance".into()],
        capabilities: vec!["physical".into()],
        ..Facts::default()
    }
}

#[test]
fn a_row_reads_the_first_state_that_fits() {
    let mut f = facts(&["gm-1", "gm-2", "gm-5", "gm-9"], &[]);
    f.linked.insert(("game".into(), "gm-2".into()));
    f.off.insert("off".into(), "switched off".into());
    let rows = [
        row("gm-1", ""),
        row("gm-2", r#","size":"L""#),
        row("gm-3", ""),
        row("gm-4", "").replace(r#""open""#, r#""done""#),
        row("gm-5", r#","size":"L""#),
        row("gm-9", r#","size":"L""#),
        row("of-1", "").replace(r#""game""#, r#""off""#),
    ];
    let mut read = read(&f, &rows.join(","));
    read.sort();
    assert_eq!(
        read,
        [
            "gm-1 ready true ",
            "gm-2 started true ",
            "gm-3 none false ",
            "gm-5 shaping false shape",
            "gm-9 parent true ",
            "of-1 project off true ",
        ]
    );
}

#[test]
fn each_row_carries_its_group_and_a_date_is_it_only_when_nothing_else_is_left() {
    let at = ["at/2026-12-31/0900", "pending", "waits"];
    let mut f = facts(&["gm-1", "gm-2", "gm-3", "gm-4", "gm-5", "gm-7"], &[at]);
    f.linked.insert(("game".into(), "gm-2".into()));
    // a skip only a person lifts outlives the date (ar-10537)
    let skip = Skip {
        rule: "compliance".into(),
        capability: String::new(),
        agent_only: false,
        fits: true,
        reason: None,
        call: "c1".into(),
    };
    let judged = Judged {
        line: "*".into(),
        dsig: "*".into(),
        skip: Some(skip),
    };
    f.judged.insert(("game".into(), "gm-7".into()), judged);
    f.ahead.insert(
        ("game".into(), "gm-5".into()),
        ("gm-1".into(), "jump".into()),
    );
    f.off.insert("off".into(), "switched off".into());
    let dated = r#","tags":["at/2026-12-31/0900"]"#;
    let rows = [
        row("gm-1", ""),
        row("gm-2", dated),
        row("gm-3", dated),
        row("gm-4", &format!(r#"{dated},"size":"L""#)),
        row("gm-5", ""),
        // dispatch lists its project and not the row
        row("gm-6", dated),
        row("gm-7", dated),
        row("of-1", dated).replace(r#""game""#, r#""off""#),
    ];
    let board = json::parse(&format!(r#"{{"rows":[{}]}}"#, rows.join(","))).unwrap();
    let report = Contract::new(&f, &board).report();
    let said = |r: &Value| ["key", "group", "reason", "on"].map(|k| field(r, k).to_string());
    let mut read: Vec<String> = report
        .at("rows")
        .items()
        .iter()
        .map(|r| said(r).join(" "))
        .collect();
    read.sort();
    assert_eq!(
        read,
        [
            "gm-1 next  ",
            "gm-2 started  ",
            "gm-3 scheduled date 2026-12-31/0900",
            "gm-4 planned plan ",
            "gm-5 planned area gm-1",
            "gm-6 stuck unlisted ",
            "gm-7 planned signoff ",
            "of-1 off off ",
        ]
    );
}

/// No route moves a check(epics) row, so one too big to start is a fault, not planned work.
#[test]
fn a_row_no_route_will_split_is_stuck_and_one_the_planner_takes_is_planned() {
    let f = facts(&["gm-1", "gm-2"], &[]);
    let big = r#","size":"L""#;
    let epics = row("gm-1", big).replace(r#""type":"fix""#, r#""type":"check","area":"epics""#);
    let rows = format!(r#"{{"rows":[{epics},{}]}}"#, row("gm-2", big));
    let report = Contract::new(&f, &json::parse(&rows).unwrap()).report();
    let said = |r: &Value| ["key", "group", "reason"].map(|k| field(r, k)).join(" ");
    let mut read: Vec<String> = report.at("rows").items().iter().map(said).collect();
    read.sort();
    assert_eq!(read, ["gm-1 stuck unplanned", "gm-2 planned plan"]);
}

/// promote refuses it, so counted ready it sat there pass after pass (ar-12138).
#[test]
fn a_row_whose_file_another_item_changes_waits_on_that_item_and_is_not_next() {
    let mut f = facts(&["gm-1", "gm-2"], &[]);
    let wait = "waits on file a/b.rs, which gm-9 changes";
    let listed = Value::obj(vec![("gate_wait", Value::Str(wait.into()))]);
    f.candidates.insert(("game".into(), "gm-1".into()), listed);
    let rows = [row("gm-1", ""), row("gm-2", "")].join(",");
    let board = json::parse(&format!(r#"{{"rows":[{rows}]}}"#)).unwrap();
    let report = Contract::new(&f, &board).report();
    let said =
        |r: &Value| ["key", "state", "group", "reason", "on"].map(|k| field(r, k).to_string());
    let mut read: Vec<String> = (report.at("rows").items().iter())
        .map(|r| said(r).join(" "))
        .collect();
    read.sort();
    assert_eq!(read, ["gm-1 waits planned file gm-9", "gm-2 ready next  "]);
}

/// Uncounted, 127 rows sat in Waiting that no surface showed, 23 of them never to start.
#[test]
fn a_row_held_in_waiting_has_its_group_and_is_in_no_other_part_of_the_report() {
    let f = facts(
        &["gm-1"],
        &[
            ["ask/k1", "dead", "that ask was cancelled"],
            ["ask/k2", "pending", "waits"],
            ["ask/k3", "clear", ""],
            ["after/gm-8", "dead", "after gm-8: no board row has that id"],
        ],
    );
    let held = |id: &str, tag: &str| row(id, &format!(r#","tags":["{tag}"]"#));
    let waiting = [
        held("gm-2", "ask/k1"),
        held("gm-3", "ask/k2"),
        held("gm-4", "ask/k3"),
        // on the board route takes this gate off; nothing does in Waiting
        held("gm-5", "after/gm-8"),
        held("gm-6", "ask/k2").replace(r#""agent""#, r#""me""#),
    ];
    let board = json::parse(&format!(
        r#"{{"rows":[{}],"waiting":[{}]}}"#,
        row("gm-1", ""),
        waiting.join(",")
    ));
    let report = Contract::new(&f, &board.unwrap()).report();
    let said = |r: &Value| ["key", "group", "on"].map(|k| field(r, k)).join(" ");
    let read: Vec<String> = report.at("waiting").items().iter().map(said).collect();
    assert_eq!(
        read,
        [
            "gm-2 stuck ask/k1",
            "gm-3 planned k2",
            "gm-4 next ",
            "gm-5 stuck after/gm-8",
        ]
    );
    assert_eq!(report.at("rows").items().len(), 1);
    assert_eq!(report.at("board_unowned_rows").f(), 0.0);
}

/// They read planned and waiting on the human, so the board held 9 rows no agent could start (2026-12-30).
#[test]
fn a_row_of_an_off_or_draft_project_is_off_on_the_board_and_in_waiting_until_its_project_is_on() {
    let gates = [["after/gm-8", "pending", "waits"]];
    let mut f = facts(&["gm-1"], &gates);
    let on = |id: &str, project: &str| {
        row(id, r#","tags":["after/gm-8"]"#).replace(r#""game""#, &format!(r#""{project}""#))
    };
    let (rows, waiting) = (
        [
            row("gm-1", ""),
            on("of-1", "off"),
            on("dr-1", "draft"),
            row("ba-1", "").replace(r#""game""#, r#""bare""#),
        ]
        .join(","),
        [
            on("of-2", "off"),
            on("dr-2", "draft"),
            on("dr-3", "draft"),
            on("gm-2", "game"),
        ]
        .join(","),
    );
    let board = json::parse(&format!(r#"{{"rows":[{rows}],"waiting":[{waiting}]}}"#)).unwrap();
    let read = |f: &Facts| -> Vec<String> {
        let report = Contract::new(f, &board).report();
        let said = |r: &Value| ["key", "group"].map(|k| field(r, k)).join(" ");
        let mut read: Vec<String> = ["rows", "waiting"]
            .iter()
            .flat_map(|part| report.at(part).items().iter().map(said).collect::<Vec<_>>())
            .collect();
        read.sort();
        read
    };
    f.off.insert("off".into(), "switched off".into());
    f.unlisted.insert("draft".into(), "it is a draft".into());
    f.unlisted.insert("bare".into(), "no checkout".into());
    f.drafts.insert("draft".into());
    f.rollup.insert(("draft".into(), "dr-3".into()));
    assert_eq!(
        read(&f),
        [
            "ba-1 planned",
            "dr-1 off",
            "dr-2 off",
            "dr-3 planned",
            "gm-1 next",
            "gm-2 planned",
            "of-1 off",
            "of-2 off"
        ]
    );
    f.off.clear();
    f.drafts.clear();
    assert!(
        read(&f).iter().all(|r| !r.ends_with(" off")),
        "back once on"
    );
}

/// A stuck row stayed in Waiting unseen: only the human can say what its dead question guarded.
#[test]
fn a_stuck_waiting_row_moves_to_the_sheet_with_its_dead_gates_and_no_other_row_moves() {
    let f = facts(
        &["gm-1"],
        &[
            ["ask/k1", "dead", "that ask was cancelled"],
            ["ask/k2", "pending", "waits"],
            ["after/gm-8", "dead", "after gm-8: no board row has that id"],
        ],
    );
    let held = |id: &str, tags: &str| row(id, &format!(r#","tags":[{tags}]"#));
    let waiting = [
        held("gm-2", r#""ask/k2","ask/k1","after/gm-8""#),
        held("gm-3", r#""ask/k2""#),
    ];
    let board = json::parse(&format!(
        r#"{{"rows":[{}],"waiting":[{}]}}"#,
        row("gm-1", ""),
        waiting.join(",")
    ));
    let report = Contract::new(&f, &board.unwrap()).report();
    let read = |r: &Value| {
        ["key", "move", "rec", "gate"]
            .map(|k| field(r, k))
            .join(" ")
    };
    let read: Vec<String> = report.at("waiting").items().iter().map(read).collect();
    assert_eq!(read, ["gm-2 sheet sheet ask/k1 after/gm-8", "gm-3   "]);
}

#[test]
fn a_row_gated_on_one_with_no_live_owner_is_unowned_and_a_cycle_too() {
    let pending = |id: &'static str| [id, "pending", "waits"];
    let gates = ["after/gm-1", "after/gm-2", "after/gm-3", "after/gm-5"].map(pending);
    let f = facts(&["gm-1", "gm-2", "gm-4", "gm-5", "gm-6"], &gates);
    let after = |id: &str, on: &str| row(id, &format!(r#","tags":["after/{on}"]"#));
    let rows = [
        row("gm-1", ""),
        after("gm-2", "gm-1"),
        row("gm-3", ""),
        after("gm-4", "gm-3"),
        after("gm-5", "gm-5"),
        after("gm-6", "gm-2"),
    ];
    // gm-3 is listed nowhere, so gm-4 waits on nobody; gm-2 and gm-6 wait on a ready row
    let mut read = read(&f, &rows.join(","));
    read.sort();
    assert_eq!(
        read,
        [
            "gm-1 ready true ",
            "gm-2 waits true ",
            "gm-3 none false ",
            "gm-4 waits false ",
            "gm-5 waits false ",
            "gm-6 waits true ",
        ]
    );
}

#[test]
fn a_gate_on_a_dropped_row_comes_off_and_one_with_a_fix_of_its_own_stays() {
    // the words of gate.rs item_line for an item with no row: a failed one can run again (ar-12084)
    let cancelled = format!("after lead{ITEM_CANCELLED}so it never closes ok");
    let gates = [
        ["after/lead", "dead", cancelled.as_str()],
        [
            "after/broke",
            "dead",
            "after broke: that item closed failed; queue it again",
        ],
        ["after/gm-8", "dead", "after/gm-8: no board row has that id"],
        ["after/2026-13-01", "dead", "no such date"],
    ];
    let f = facts(&["gm-1", "gm-2", "gm-3", "gm-4"], &gates);
    let rows = [
        row("gm-1", r#","tags":["after/gm-8"],"size":"L""#),
        row("gm-2", r#","tags":["after/2026-13-01"]"#),
        row("gm-3", r#","tags":["after/lead"]"#),
        row("gm-4", r#","tags":["after/broke"]"#),
    ];
    let read = read(&f, &rows.join(","));
    let moved = [
        "gm-1 waits false ungate",
        "gm-2 waits false ",
        "gm-3 waits false ungate",
        "gm-4 waits false ",
    ];
    assert_eq!(read, moved);
}

/// `key state owner live: why` of each row, sorted; a row with a move has it in brackets.
fn said(facts: &Facts, rows: &[String]) -> Vec<String> {
    let board = json::parse(&format!(r#"{{"rows":[{}]}}"#, rows.join(","))).unwrap();
    let report = Contract::new(facts, &board).report();
    let line = |r: &Value| {
        let of = |k| field(r, k);
        let live = if r.at("live").truthy() {
            "live"
        } else {
            "unowned"
        };
        let moves = match of("move") {
            "" => String::new(),
            m => format!(" [{m}]"),
        };
        format!(
            "{} {}, {}, {live}: {}{moves}",
            of("key"),
            of("state"),
            of("owner"),
            of("why")
        )
    };
    let mut lines: Vec<String> = report.at("rows").items().iter().map(line).collect();
    lines.sort();
    lines
}

/// Facts that list `gm-1` and on, each with its candidate fields, under `gates`.
fn listed(fields: &[&str], gates: &[[&str; 3]]) -> Facts {
    let mut f = facts(&[], gates);
    for (i, more) in fields.iter().enumerate() {
        let id = ("game".to_string(), format!("gm-{}", i + 1));
        f.candidates.insert(id, json::parse(more).unwrap());
    }
    f
}

const DATE: [&str; 3] = ["at/2099-01-01/0000", "pending", "waits"];
const DATED: &str = r#","tags":["at/2099-01-01/0000"]"#;

/// No sheet answer changes the worker list, so the row has an owner and no move (ar-7864, ar-12140).
#[test]
fn a_row_no_worker_takes_is_held_by_the_worker_list_and_moves_nowhere() {
    let none = r#"{"nobody":"no worker reads the agent lane"}"#;
    let tier3 = r#"{"nobody":"tier3 only: no day worker reads the agent lane"}"#;
    let f = listed(&[none, none, tier3], &[DATE]);
    let rows = [row("gm-1", ""), row("gm-2", DATED), row("gm-3", "")];
    assert_eq!(
        said(&f, &rows),
        [
            "gm-1 human, the human, by giving it a worker, live: no worker takes it: no worker reads the agent lane",
            "gm-2 waits, the clearer of its gate, live: #at/2099-01-01/0000",
            "gm-3 ready, dispatch, live: ",
        ]
    );
}

#[test]
fn route_shapes_a_row_too_big_or_unbriefed_or_past_a_switched_off_planner() {
    let kind = r#"{"off":"kind epic is off"}"#;
    let mut f = listed(&["{}", "{}", "{}", "{}", kind, "{}"], &[DATE]);
    f.plan_wait = "#plan, waits on inbox-plan, but inbox-plan is off".into();
    let big = r#","size":"l""#;
    let rows = [
        row("gm-1", big),
        row("gm-2", r#","size":"S","unbriefed":true"#),
        row("gm-3", r#","size":"M","tags":["plan"]"#),
        row("gm-4", r#","size":"M""#),
        row("gm-5", big).replace(r#""fix""#, r#""epic""#),
        // promote refuses it until the gate clears, so it reads the gate
        row("gm-6", &format!("{big}{DATED}")),
    ];
    let shape = "shaping, a shaping item, by route, unowned";
    assert_eq!(
        said(&f, &rows),
        [
            format!("gm-1 {shape}: needs shaping (size L) [shape]"),
            format!("gm-2 {shape}: needs shaping (no brief) [shape]"),
            format!("gm-3 {shape}: {} [shape]", f.plan_wait),
            "gm-4 ready, dispatch, live: ".into(),
            "gm-5 human, the human, by turning its kind on, live: kind epic is off, so no worker or judge reads it on the lane".into(),
            "gm-6 waits, the clearer of its gate, live: #at/2099-01-01/0000".into(),
        ]
    );
    // NEGATIVE CONTROL: with the planner on, the #plan row is its work
    f.plan_wait = "#plan, waits on inbox-plan".into();
    assert_eq!(
        said(&f, &rows)[2],
        "gm-3 shaping, the planner, live: #plan, waits on inbox-plan"
    );
}

#[test]
fn a_gate_has_an_owner_until_its_ask_dies_and_a_row_after_it_loses_its_owner_too() {
    let rows = [
        row("gm-1", r#","tags":["ask/a1"]"#),
        row("gm-2", r#","tags":["after/gm-1"]"#),
    ];
    let after = ["after/gm-1", "pending", "waits"];
    let of = |ask| listed(&["{}", "{}"], &[ask, after]);
    assert_eq!(
        said(&of(["ask/a1", "pending", "waits"]), &rows),
        [
            "gm-1 human, the human, by one ask, live: #ask/a1",
            "gm-2 waits, the clearer of its gate, live: #after/gm-1",
        ]
    );
    assert_eq!(
        said(&of(["ask/a1", "dead", "that ask was cancelled"]), &rows),
        [
            "gm-1 human, the human, by one ask, unowned: #ask/a1 never clears: that ask was cancelled",
            "gm-2 waits, the clearer of its gate, unowned: #after/gm-1, whose owner is not live",
        ]
    );
}

/// Route never moves a row fleet-triage filed by key: triage owns its text.
#[test]
fn a_keyed_row_and_a_rule_no_route_maps_carry_no_move() {
    let mut f = facts(&["gm-1", "gm-2"], &[]);
    for (id, rule) in [("gm-1", "auth"), ("gm-2", "fits")] {
        let skip = Skip {
            rule: rule.into(),
            capability: String::new(),
            agent_only: false,
            fits: true,
            reason: None,
            call: "c1".into(),
        };
        let judged = Judged {
            line: "*".into(),
            dsig: "*".into(),
            skip: Some(skip),
        };
        f.judged.insert(("game".into(), id.into()), judged);
    }
    let keyed = "check(watch): board-chain tripped since 2026-11-05, expected: x #high";
    let rows = [
        row("gm-1", "").replace("fix(game): x", keyed),
        row("gm-2", ""),
    ];
    assert_eq!(
        said(&f, &rows),
        [
            "gm-1 skipped, fleet-triage triage, its route, live: judge: auth: no reason",
            "gm-2 skipped, none, unowned: judge: fits: no reason: a rule no route maps",
        ]
    );
}

#[test]
fn a_skip_moves_its_row_by_rule_and_only_a_person_s_act_is_a_sheet_row() {
    let judged = |rule: &str, capability: &str| Judged {
        line: "*".into(),
        dsig: "*".into(),
        skip: Some(Skip {
            rule: rule.into(),
            capability: capability.into(),
            agent_only: false,
            fits: true,
            reason: Some("after gm-1".into()),
            call: "c1".into(),
        }),
    };
    let mut f = facts(
        &["gm-1", "gm-2", "gm-3", "gm-4", "gm-5", "gm-6", "gm-7"],
        &[],
    );
    for (id, rule, cap) in [
        ("gm-2", "waits", ""),
        ("gm-3", "split", ""),
        ("gm-4", "auth", "physical"),
        ("gm-5", "auth", "taste"),
        ("gm-6", "gone", ""),
        ("gm-7", "compliance", ""),
    ] {
        f.judged
            .insert(("game".into(), id.into()), judged(rule, cap));
    }
    let rows = ["gm-1", "gm-2", "gm-3", "gm-4", "gm-5", "gm-6", "gm-7"].map(|id| row(id, ""));
    let mut read = read(&f, &rows.join(","));
    read.sort();
    assert_eq!(
        read,
        [
            "gm-1 ready true ",
            "gm-2 waits false gate",
            "gm-3 shaping false shape",
            "gm-4 human false sheet",
            "gm-5 shaping false shape",
            "gm-6 skipped false ",
            "gm-7 human false sheet",
        ]
    );
}

#[test]
fn a_human_rules_skip_goes_to_the_sheet_by_the_person_it_names_and_a_class_to_an_ask() {
    // the skip's rule, capability and agent-only mark, and its row's move, recommendation and capability
    let cases = [
        (
            ("auth", "physical", false),
            ["sheet", "sheet, capability: physical", "physical"],
        ),
        (("auth", "", false), ["shape", "", ""]),
        (("auth", "", true), ["shape", "", ""]),
        // a decision class, and a label that is neither key nor class
        (("auth", "taste", false), ["shape", "ask", "taste"]),
        (
            ("auth", "prod-write", false),
            ["shape", "ask", "prod-write"],
        ),
        // a compliance skip needs no key, unless the judge read it as agent work (ar-10102)
        (("compliance", "", false), ["sheet", "start", ""]),
        (("compliance", "", true), ["shape", "", ""]),
    ];
    for ((rule, capability, agent_only), want) in cases {
        let mut f = facts(&["gm-1"], &[]);
        let skip = Skip {
            rule: rule.into(),
            capability: capability.into(),
            agent_only,
            fits: true,
            reason: None,
            call: "c1".into(),
        };
        let judged = Judged {
            line: "*".into(),
            dsig: "*".into(),
            skip: Some(skip),
        };
        f.judged.insert(("game".into(), "gm-1".into()), judged);
        let board = json::parse(&format!(r#"{{"rows":[{}]}}"#, row("gm-1", ""))).unwrap();
        let report = Contract::new(&f, &board).report();
        let got = &report.at("rows").items()[0];
        let got = ["move", "rec", "cap"].map(|k| field(got, k).to_string());
        assert_eq!(got, want, "{rule} {capability:?} {agent_only}");
    }
}

#[test]
fn a_sheet_line_recommends_the_human_sheet_only_with_a_capability_key() {
    assert_eq!(sheet("w", "auth", "").said("rec"), Some("start"));
    let keyed = sheet("w", "auth", "physical");
    assert_eq!(keyed.said("rec"), Some("sheet, capability: physical"));
}

#[test]
fn a_row_says_what_its_shape_still_needs_and_an_epic_needs_only_a_plan() {
    let needs = |row: &str, listed: Option<&str>, tags: &[&str]| {
        let listed = listed.map(|l| json::parse(l).unwrap());
        shape_needs(&json::parse(row).unwrap(), listed.as_ref(), tags).join(", ")
    };
    let big = r#"{"type":"feat","size":"xl","unbriefed":true}"#;
    assert_eq!(needs(big, None, &["plan"]), "#plan, size XL, no brief");
    assert_eq!(
        needs(big, Some(r#"{"plan":true}"#), &[]),
        "#plan, size XL, no brief"
    );
    assert_eq!(needs(r#"{"type":"feat","size":"L"}"#, None, &[]), "size L");
    let epic = big.replace("feat", "epic");
    assert_eq!(needs(&epic, None, &["plan"]), "#plan");
    // NEGATIVE CONTROL: a row dispatch lists with no plan, sized to start and briefed
    let ready = r#"{"type":"fix","size":"M","unbriefed":false}"#;
    assert_eq!(needs(ready, Some(r#"{"plan":false}"#), &["fix"]), "");
}
