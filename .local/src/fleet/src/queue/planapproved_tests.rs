use super::*;
use crate::queue::storytest::Fake;
use fleet_base::test_util::{write, Scratch};
use std::cell::RefCell;

type AddFn<'a> = dyn Fn(&[&str]) -> (i32, String, u64, bool) + 'a;

const HUMAN: &str = r#"{"kind":"human","claude":true,"headless":false}"#;
const CHAIN: &str = "# P\n\nepic: ag-1\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n";
const PROPOSAL: &str = "# P\n\nepic: new epic(ui): a lobby\n\n## Reviewed\n\n- Overlap: ag-1 and ag-2 are other work.\n- Standards: none\n";
/// What the fake where report says of a chain: phase 1 running here, phase 2 on the board.
const PLACED: &str = "running  ag-3  one  has it: s-1\non the board  ag-4  two  waits on ag-3\n";
const FILED: &str = "- [ ] epic(ui): a lobby #plan/p <!-- id:ag-9 -->";

fn placed(_: &str) -> Option<Placed> {
    Some((false, PLACED.into()))
}

/// A scratch dir holding the plan `p.md`, and the ledger beside it.
struct T(Scratch);

impl T {
    fn new(text: &str) -> T {
        let t = T(Scratch::new("pappr"));
        write(&t.plan(), text);
        t
    }
    fn plan(&self) -> PathBuf {
        self.0 .0.join("plans/p.md")
    }
    fn path(&self) -> String {
        self.plan().display().to_string()
    }
    fn text(&self) -> String {
        std::fs::read_to_string(self.plan()).unwrap()
    }
    fn approval<'a>(
        &self,
        who: &'a Caller,
        notes: &'a dyn Notes,
        add: &'a AddFn<'a>,
    ) -> Approval<'a> {
        Approval {
            plan: self.path(),
            project: "agame".into(),
            board: "agame".into(),
            session: "s-1".into(),
            ledger: self.0 .0.join("plans/approved.jsonl"),
            caller: who,
            notes,
            add,
            place: &placed,
        }
    }
    /// The chain log as `outcome open rc` lines (`null` for no rc).
    fn log(&self) -> Vec<String> {
        let s = std::fs::read_to_string(self.0 .0.join("plans/approved-chains.jsonl"))
            .unwrap_or_default();
        let one = |l: &str| {
            let v = json::parse(l).unwrap();
            format!(
                "{} {} {}",
                v.at("outcome").as_str().unwrap(),
                v.at("open").to_json(),
                v.at("rc").to_json()
            )
        };
        s.lines().map(one).collect()
    }
}

/// A fake `agent-queue add`: records its words, answers `rc`, `out`, `secs` and whether a signal came.
struct Add {
    out: (i32, &'static str, u64, bool),
    calls: RefCell<Vec<String>>,
}

impl Add {
    fn new(rc: i32, out: &'static str) -> Add {
        Add {
            out: (rc, out, 1, false),
            calls: RefCell::new(Vec::new()),
        }
    }
    fn run(&self, w: &[&str]) -> (i32, String, u64, bool) {
        self.calls.borrow_mut().push(w.join(" "));
        (self.out.0, self.out.1.into(), self.out.2, self.out.3)
    }
    fn words(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

fn said(t: &T, who: &str, notes: &Fake, add: &Add) -> String {
    let who = Caller::parse(who);
    approve(&t.approval(&who, notes, &|w| add.run(w))).join(" ")
}

#[test]
fn an_approved_plan_writes_its_real_path_project_and_session() {
    let t = T::new("# P\n");
    let (who, notes) = (Caller::parse(HUMAN), Fake::new(&[]));
    t.approval(&who, &notes, &|_| (0, String::new(), 0, false))
        .line("plan", &[("cwd", Value::Str("/w".into()))]);
    let v = json::parse(
        std::fs::read_to_string(t.0 .0.join("plans/approved.jsonl"))
            .unwrap()
            .trim(),
    )
    .unwrap();
    assert_eq!(v.at("plan").as_str(), Some(t.path().as_str()));
    assert_eq!(
        (
            v.at("project").as_str(),
            v.at("session").as_str(),
            v.at("cwd").as_str()
        ),
        (Some("agame"), Some("s-1"), Some("/w"))
    );
    assert!(matches!(v.at("epoch"), Value::Num(n) if *n > 0.0));
}

#[test]
fn no_file_path_a_subagents_plan_or_a_missing_file_earns_no_plan() {
    let t = T::new("# P\n");
    let doc =
        |r: &str| json::parse(&format!(r#"{{"session_id":"s-1","tool_response":{r}}}"#)).unwrap();
    let real = format!(
        r#"{{"plan":"x","isAgent":false,"filePath":"{}"}}"#,
        t.path()
    );
    assert_eq!(plan_path(&doc(&real)), Some(t.path()));
    assert_eq!(plan_path(&doc(r#""rejected""#)), None);
    assert_eq!(plan_path(&doc(&real.replace("false", "true"))), None);
    assert_eq!(plan_path(&doc(r#"{"filePath":"/no/such/p.md"}"#)), None);
}

#[test]
fn an_approved_epic_new_is_filed_through_the_one_intake_path_and_the_plan_line_takes_the_id() {
    let t = T::new(PROPOSAL);
    let notes = Fake::new(&[("ptask", 0, FILED)]);
    let out = said(&t, HUMAN, &notes, &Add::new(0, ""));
    assert!(out.contains("filed as ag-9"), "{out}");
    assert!(notes.saw("ptask agame add -- epic(ui): a lobby #plan/p"));
    assert!(t.text().contains("\nepic: ag-9\n"), "{}", t.text());
}

#[test]
fn an_epic_new_filed_on_the_overlap_projects_board_is_ledgered_there() {
    let reg = Registry::parse(
        r#"{"trackers":{"agame":{"lab":"personal"},"other":{"lab":"personal","code":"ot"}}}"#,
    )
    .unwrap();
    let text = PROPOSAL.replace("ag-1 and ag-2", "ot-1 and ot-2");
    assert_eq!(
        plan_project(&text, &reg, &|_| None).as_deref(),
        Some("other")
    );
    let t = T::new(&text);
    let notes = Fake::new(&[("ptask", 0, &FILED.replace("ag-9", "ot-9"))]);
    let who = Caller::parse(HUMAN);
    let mut a = t.approval(&who, &notes, &|_| (0, String::new(), 0, false));
    (a.project, a.board) = ("other".into(), "other".into());
    a.line("plan", &[]);
    assert!(approve(&a).join(" ").contains("filed as ot-9"));
    assert!(notes.saw("ptask other add -- epic(ui): a lobby #plan/p"));
    assert!(std::fs::read_to_string(&a.ledger)
        .unwrap()
        .contains(r#""project":"other""#));
}

#[test]
fn an_epic_new_sent_to_the_outbox_stays_in_the_plan_pending() {
    let t = T::new(PROPOSAL);
    let notes = Fake::new(&[(
        "ptask",
        4,
        "inboxed: - [ ] #p:agame epic(ui): a lobby #plan/p",
    )]);
    assert!(said(&t, HUMAN, &notes, &Add::new(0, "")).contains("went to the outbox"));
    assert!(t.text().contains("epic: new epic(ui): a lobby"));
}

#[test]
fn a_refused_epic_new_is_reported_back_with_what_notes_said() {
    let t = T::new(PROPOSAL);
    let notes = Fake::new(&[(
        "ptask",
        1,
        "epic(views) names no system of agame, so nothing was added",
    )]);
    let out = said(&t, HUMAN, &notes, &Add::new(0, ""));
    assert!(
        out.contains("notes exit 1") && out.contains("names no system of agame"),
        "{out}"
    );
    assert!(t.text().contains("epic: new epic(ui)"));
}

#[test]
fn an_epic_new_already_proposed_or_a_plan_with_none_calls_no_ptask() {
    let t = T::new(PROPOSAL);
    // The trace shows the proposal added: no second one.
    let seen =
        r##"{"action":"added","lane":"agent","id":"ag-9","text":"epic(ui): a lobby #plan/p"}"##;
    let notes = Fake::new(&[("log", 0, seen), ("ptask", 0, FILED)]);
    assert_eq!(said(&t, HUMAN, &notes, &Add::new(0, "")), "");
    write(&t.plan(), "# P\n\nepic: ag-1\n");
    assert_eq!(said(&t, HUMAN, &notes, &Add::new(0, "")), "");
    assert!(!notes.saw("ptask"));
}

#[test]
fn an_epic_new_whose_verdict_cannot_be_read_is_not_proposed_and_the_session_is_told() {
    let t = T::new(PROPOSAL);
    let notes = Fake::new(&[("log", 2, "notes: index locked")]);
    let out = said(&t, HUMAN, &notes, &Add::new(0, ""));
    assert!(
        out.contains("could not read whether it already was"),
        "{out}"
    );
    assert!(!notes.saw("ptask"));
}

#[test]
fn a_human_session_files_the_chain_and_keeps_the_first_open_phase_running() {
    let t = T::new(CHAIN);
    let add = Add::new(0, "queued 2 items");
    let out = said(&t, HUMAN, &Fake::new(&[]), &add);
    assert!(out.contains("running  ag-3  one  has it: s-1"), "{out}");
    assert_eq!(
        add.words(),
        [format!(
            "--plan {} --project agame --from auto:plans --keep 1",
            t.path()
        )]
    );
    // the started line goes before the add, so a killed hook still leaves one
    assert_eq!(t.log(), ["started 2 null", "filed 2 0"]);
}

#[test]
fn a_session_working_a_queue_item_keeps_no_phase() {
    let t = T::new(CHAIN);
    let add = Add::new(0, "");
    said(
        &t,
        r#"{"kind":"session","item":"x-p1","claude":true,"headless":false}"#,
        &Fake::new(&[]),
        &add,
    );
    assert_eq!(
        add.words(),
        [format!(
            "--plan {} --project agame --from auto:plans",
            t.path()
        )]
    );
}

#[test]
fn a_plan_with_one_open_phase_files_nothing() {
    let t = T::new("# P\n\nepic: ag-1\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n");
    let add = Add::new(0, "");
    assert_eq!(said(&t, HUMAN, &Fake::new(&[]), &add), "");
    assert!(add.words().is_empty());
    assert_eq!(t.log(), ["not a chain 1 null"]);
}

#[test]
fn a_plan_already_queued_or_held_says_nothing_and_a_failed_add_is_told() {
    let t = T::new(CHAIN);
    let cases = [
        (
            EX_PLACED,
            "agent-queue: nothing was added: the phases of p.md are on the board or in the queue already",
        ),
        (5, "held: epic waits"),
        (1, "agent-queue: unknown project: agame"),
    ];
    let out: Vec<String> = cases
        .iter()
        .map(|(rc, o)| said(&t, HUMAN, &Fake::new(&[]), &Add::new(*rc, o)))
        .collect();
    assert_eq!((out[0].as_str(), out[1].as_str()), ("", ""));
    assert!(
        out[2].contains("was not queued (agent-queue exit 1)"),
        "{}",
        out[2]
    );
    assert!(out[2].contains(&format!(
        "File it with agent-queue add --plan {} --from auto:plans.",
        t.path()
    )));
    let done: Vec<String> = t
        .log()
        .into_iter()
        .filter(|l| !l.starts_with("started"))
        .collect();
    assert_eq!(done, ["already queued 2 9", "held 2 5", "refused 2 1"]);
}

#[test]
fn a_chain_filed_before_with_something_wrong_says_what() {
    let t = T::new(CHAIN);
    let who = Caller::parse(HUMAN);
    let notes = Fake::new(&[]);
    let add = |_: &[&str]| (EX_PLACED, String::new(), 1, false);
    let wrong = "not filed  two\n  wrong: phase 2 has no row and no item\n";
    let place = |_: &str| Some((true, wrong.to_string()));
    let mut a = t.approval(&who, &notes, &add);
    a.place = &place;
    let out = approve(&a).join(" ");
    assert!(
        out.contains("something in it is wrong") && out.contains(wrong),
        "{out}"
    );
}

#[test]
fn an_add_killed_past_its_bound_is_told_and_logged_timed_out() {
    let t = T::new(CHAIN);
    let out = said(&t, HUMAN, &Fake::new(&[]), &Add::new(124, ""));
    for s in [
        "was not queued: agent-queue gave up",
        "past 60s",
        "fleet-dispatch reap files it",
    ] {
        assert!(out.contains(s), "{s}: {out}");
    }
    assert_eq!(t.log(), ["started 2 null", "timed out 2 124"]);
}

#[test]
fn a_signal_during_the_add_logs_interrupted_or_the_adds_own_outcome_when_it_finished() {
    let t = T::new(CHAIN);
    let mut add = Add::new(143, "");
    add.out.3 = true;
    let out = said(&t, HUMAN, &Fake::new(&[]), &add);
    assert!(
        out.contains("the hook was stopped during the add (exit 143)"),
        "{out}"
    );
    add.out.0 = 0;
    said(&t, HUMAN, &Fake::new(&[]), &add);
    let done: Vec<String> = t
        .log()
        .into_iter()
        .filter(|l| !l.starts_with("started"))
        .collect();
    assert_eq!(done, ["interrupted 2 143", "filed 2 0"]);
}

#[test]
fn an_epic_new_filed_in_the_approval_queues_its_chain_and_keeps_phase_1_here() {
    let t = T::new(&format!(
        "{PROPOSAL}\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n"
    ));
    let add = Add::new(0, "");
    let out = said(&t, HUMAN, &Fake::new(&[("ptask", 0, FILED)]), &add);
    // kept like any hand approval's, or dispatch starts phase 1 beside the session already on it
    assert_eq!(
        add.words(),
        [format!(
            "--plan {} --project agame --from auto:plans --keep 1",
            t.path()
        )]
    );
    assert!(
        out.contains("filed as ag-9") && out.contains("running  ag-3  one  has it: s-1"),
        "{out}"
    );
    assert_eq!(t.log(), ["started 2 null", "filed 2 0"]);
}

#[test]
fn an_epic_new_sent_to_the_outbox_logs_its_chain_as_held() {
    let t = T::new(&format!(
        "{PROPOSAL}\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n"
    ));
    let add = Add::new(5, "held: epic waits");
    let notes = Fake::new(&[(
        "ptask",
        4,
        "inboxed: - [ ] #p:agame epic(ui): a lobby #plan/p",
    )]);
    let out = said(&t, HUMAN, &notes, &add);
    assert!(
        out.contains("went to the outbox") && !out.contains("on the board  ag-4"),
        "{out}"
    );
    assert_eq!(t.log(), ["started 2 null", "held 2 5"]);
}

#[test]
fn a_refused_epic_new_queues_no_chain() {
    let t = T::new(&format!(
        "{PROPOSAL}\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n"
    ));
    let add = Add::new(0, "");
    let notes = Fake::new(&[("ptask", 1, "names no system of agame")]);
    assert!(said(&t, HUMAN, &notes, &add).contains("notes exit 1"));
    assert!(add.words().is_empty() && t.log().is_empty());
}

#[test]
fn a_chain_whose_urgent_row_only_the_human_can_raise_says_so_though_the_add_succeeded() {
    let t = T::new("# P\n\n## Phases\n\n- [ ] P1 one (urgent)\n- [ ] P2 two\n");
    let out = said(
        &t,
        HUMAN,
        &Fake::new(&[]),
        &Add::new(
            0,
            "agent-queue: row agame:ag-3 (p-p1) is not raised to #urgent, so a patch cut skips it",
        ),
    );
    assert!(
        out.contains("row agame:ag-3 (p-p1) is not raised to #urgent")
            && out.contains("on the board  ag-4"),
        "{out}"
    );
}

#[test]
fn an_epic_new_chain_with_an_unknown_verdict_logs_a_note_and_tells_the_session_it_was_not_queued() {
    let t = T::new(&format!(
        "{PROPOSAL}\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n"
    ));
    let (notes, add) = (
        Fake::new(&[("log", 2, "notes: index locked")]),
        Add::new(0, ""),
    );
    let out = said(&t, HUMAN, &notes, &add);
    assert!(
        out.contains("could not read whether it already was") && out.contains("was not queued"),
        "{out}"
    );
    assert!(out.contains(&format!(
        "add --plan {} --project agame --from auto:plans",
        t.path()
    )));
    assert!(add.words().is_empty() && !notes.saw("ptask"));
    assert_eq!(t.log(), ["epic unknown 2 null"]);
}

#[test]
fn an_approvals_line_names_each_pr_of_its_merges_line_at_its_head() {
    let t = T::new("# P\n");
    let (who, notes) = (Caller::parse(HUMAN), Fake::new(&[]));
    let a = t.approval(&who, &notes, &|_| (0, String::new(), 0, false));
    a.line("plan", &[named(&["o/r#7@abc".into(), "o/r#8".into()])]);
    a.line("plan", &[named(&[])]);
    let log = std::fs::read_to_string(t.0 .0.join("plans/approved.jsonl")).unwrap();
    let merges: Vec<String> = log
        .lines()
        .map(|l| json::parse(l).unwrap().at("merges").to_json())
        .collect();
    assert_eq!(merges, [r#"["o/r#7@abc","o/r#8"]"#, "[]"]);
}
