use super::*;
use fleet_base::test_util::{write, Scratch};

type Run = dyn Fn(&[&str]) -> Option<String>;

const MAP: &str = r#"{"paths":{},"trackers":{"aninfra":{"type":"infra"},"untyped":{},"labbed":{"lab":"personal","code":"lb"},"other":{"lab":"personal","code":"ot"},"sibling":{"board":"labbed"}}}"#;
const DOC: &str = "Chain: a plan with more than one open phase files a chain. Why: one\nPhases: a plan with more than one phase marks each. Why: two\nOwners: a plan whose changes name code lists owners. Why: three\nRemoves: a plan names what it deletes. Why: four\nRejected: a plan names the option it turned down. Why: five\nEpic: a plan serves an epic. Why: six\n## Target\nDepth: none\n";
const SYS: &str = r#"[{"id":"ci"},{"id":"ui"}]"#;
const LOBBY: &str = "epic(ui): a lobby the player can open";

/// A plan that passes the base standard, its variable lines as fields (a whole line, empty for none).
struct P {
    adds: &'static str,
    removes: &'static str,
    rejected: &'static str,
    owners: &'static str,
    overlap: &'static str,
}

impl Default for P {
    fn default() -> P {
        P {
            adds: "one doc row.",
            removes: "Removes: none: a doc row replaces nothing.",
            rejected: "Rejected: the other way.",
            owners: "",
            overlap: "no open rows.",
        }
    }
}

impl P {
    fn s(&self) -> String {
        let line = |l: &str| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{l}\n")
            }
        };
        format!("# A plan\n\n## Changes\n\nAdds: {}\n{}Files: no rows.\n\n## Approach\n\nWhat we will do.\n\n{}\n## Reviewed\n\n- Existing: the readers.\n- Overlap: {}\n{}- Standards: `~/docs/standards.md`\n\n## Risks\n\nSmall.\n", self.adds, line(self.removes), line(self.rejected), self.overlap, line(self.owners))
    }
}

fn base() -> String {
    P::default().s()
}

/// A `## Phases` section with one ticked and `n` open lines.
fn phases(n: usize) -> String {
    (1..=n).fold("\n## Phases\n\n- [x] P1 done (#1)\n".into(), |s, i| {
        format!("{s}- [ ] P{} p\n", i + 1)
    })
}

fn with(extra: &str) -> String {
    format!("{}{extra}", base())
}

fn proposal(title: &str, overlap: &str) -> String {
    format!(
        "epic: new {title}\n\n{}",
        P {
            overlap: Box::leak(overlap.to_string().into_boxed_str()),
            ..P::default()
        }
        .s()
    )
}

/// The tools the hook asks: fact-owners, project-stage-check's systems (none when `systems` is empty)
/// and the one shortlist `notes ptask similar` prints (none when `sim` is empty).
fn fake(sim: &'static str, systems: &'static str) -> impl Fn(&[&str]) -> Option<String> {
    move |a| {
        if a[0].ends_with("fact-owners") {
            return Some("kinds\n.local/src/fleet/src/queue/add.rs\nholds\n".into());
        }
        let out = match a[0] {
            "project-stage-check" if a[1] == "other" => r#"[{"id":"gameplay"}]"#,
            "project-stage-check" => systems,
            _ if a.contains(&"similar") => sim,
            _ => "",
        };
        (!out.is_empty()).then(|| out.to_string())
    }
}

fn nothing(_: &[&str]) -> Option<String> {
    None
}

fn has(out: &str, subs: &[&str]) {
    for s in subs {
        assert!(out.contains(s), "missing {s:?} in {out:?}");
    }
}

fn val(kv: Vec<(&str, Value)>) -> Value {
    Value::obj(kv)
}

fn st(s: &str) -> Value {
    Value::Str(s.into())
}

/// A scratch HOME: the doc, a work dir per project, and lab sheets for the two boards.
struct H(Scratch);

impl H {
    fn new() -> H {
        let h = H(Scratch::new("pstd"));
        write(&h.at(".local/src/docs/planning.md"), DOC);
        for p in ["aninfra", "untyped", "labbed", "other", "sibling"] {
            std::fs::create_dir_all(h.at(&format!("work/{p}"))).unwrap();
        }
        write(&h.at(".notes/lab/projects/current/labbed/README.md"), "- [ ] epic(ci): ci to standard #high <!-- id:lb-1 -->\n- [ ] fix(ci): a story #of/lb-1 #owner/agent <!-- id:lb-2 -->\n- [ ] epic(ci): move jobs to standard runners #high <!-- id:lb-3 -->\n");
        write(&h.at(".notes/lab/projects/current/other/README.md"), "- [ ] epic(gameplay): school days <!-- id:ot-1 -->\n- [ ] fix(gameplay): a story #of/ot-1 <!-- id:ot-2 -->\n");
        h
    }
    fn at(&self, rel: &str) -> PathBuf {
        self.0 .0.join(rel)
    }
    fn home(&self) -> String {
        self.0 .0.display().to_string()
    }
    /// The hook's answer to `input` as text: the deny reason or context, empty for silence.
    fn ask(&self, input: &Value, run: &Run) -> String {
        let w = World {
            home: self.home(),
            reg: Registry::parse(MAP),
            done: self.at(".agent/queue/done"),
            run,
        };
        match decide(input, &w) {
            None => String::new(),
            Some(Said::Deny(r)) => r,
            Some(Said::Context(_, c)) => c,
        }
    }
    fn gate(&self, project: &str, plan: &str, run: &Run) -> String {
        let cwd = self.at(&format!("work/{project}")).display().to_string();
        let ti = val(vec![("plan", st(plan))]);
        self.ask(
            &val(vec![
                ("hook_event_name", st("PreToolUse")),
                ("tool_name", st("ExitPlanMode")),
                ("cwd", st(&cwd)),
                ("tool_input", ti),
            ]),
            run,
        )
    }
    fn prompt(&self, project: &str, mode: &str, extra: Vec<(&str, Value)>, run: &Run) -> String {
        let cwd = self.at(&format!("work/{project}")).display().to_string();
        let mut kv = vec![
            ("hook_event_name", st("UserPromptSubmit")),
            ("permission_mode", st(mode)),
            ("cwd", st(&cwd)),
        ];
        kv.extend(extra);
        self.ask(&val(kv), run)
    }
    /// An Edit, Write or MultiEdit of `path`.
    fn tool(&self, tool: &str, path: &Path, ti: Vec<(&str, Value)>) -> String {
        let mut all = vec![("file_path", st(&path.display().to_string()))];
        all.extend(ti);
        self.ask(
            &val(vec![
                ("hook_event_name", st("PreToolUse")),
                ("tool_name", st(tool)),
                ("tool_input", val(all)),
            ]),
            &nothing,
        )
    }
    fn edit(&self, path: &Path, old: &str, new: &str) -> String {
        self.tool(
            "Edit",
            path,
            vec![("old_string", st(old)), ("new_string", st(new))],
        )
    }
    fn write(&self, path: &Path, content: &str) -> String {
        self.tool("Write", path, vec![("content", st(content))])
    }
}

fn untyped(plan: &str) -> String {
    H::new().gate("untyped", plan, &fake("", SYS))
}

#[test]
fn a_complete_base_plan_passes_and_the_sections_table_is_not_checked() {
    assert_eq!(untyped(&base()), "");
    assert_eq!(
        untyped("# A plan\n\n## Changes\n\nRemoves: none: one new doc row, nothing replaced.\n"),
        ""
    );
    assert_eq!(
        untyped(
            &base()
                .replace("Small.", "n/a")
                .replace("- Standards: `~/docs/standards.md`\n", "")
        ),
        ""
    );
}

#[test]
fn a_multi_phase_plan_that_runs_in_one_session_is_denied() {
    let out = untyped(&with(&format!(
        "\nRun with /one-shot, one phase after another in this session.\n{}",
        phases(2)
    )));
    has(
        &out,
        &[
            "plan-standard: 1 gap",
            "2 open phases run as a chain",
            "never \"Run with /one-shot, one phase after another in this session\"",
        ],
    );
    let out = untyped(&with(&format!(
        "\nAll of this is harness work, run attended in a single session.\n{}",
        phases(3)
    )));
    has(&out, &["3 open phases run as a chain"]);
}

#[test]
fn one_open_phase_or_session_words_that_run_nothing_pass_the_chain_check() {
    let run_it = "\nRun with /one-shot, one phase after another in this session.\n";
    assert_eq!(untyped(&with(&format!("{run_it}{}", phases(1)))), "");
    for ok in [
        "Answers given in this session: none.\nP1 was built in this session.",
        "The old text said \"Run phases back to back in this session\".",
        "```\nrun it all in this session\n```",
        "Never run phases in this session; file them as a chain.",
    ] {
        assert_eq!(
            untyped(&with(&format!("\n{ok}\n{}", phases(2)))),
            "",
            "{ok}"
        );
    }
}

#[test]
fn the_chain_check_counts_open_phases_as_the_queue_does() {
    let out = untyped(&with(
        "\nRun them all in one session.\n\n## Phases\n\n* [ ] p1\n* [ ] p2\n",
    ));
    has(&out, &["2 open phases run as a chain"]);
    assert_eq!(
        untyped(&with(
            "\nRun them all in one session.\n\n## Phases\n\n- [ ] p1\n  - [ ] a step inside p1\n"
        )),
        ""
    );
}

#[test]
fn a_phase_marker_add_plan_would_refuse_is_denied_and_one_it_accepts_passes() {
    let ok = "\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs the parser from P1)\n- [ ] P3 three (after 1, 2; needs both outputs)\n";
    assert_eq!(untyped(&with(ok)), "");
    // A run of one phase's sub-phases is read, not denied (ar-12455).
    let run = "\n## Phases\n\n- [ ] P1 one\n- [ ] P1a a\n- [ ] P1b b\n- [ ] P2 two (after 1a-1b; needs both)\n";
    assert_eq!(untyped(&with(run)), "");
    for (bad, want) in [
        (
            "- [ ] P2 two (after 1)\n",
            "phase 2: (after 1) names no result it consumes",
        ),
        (
            "- [ ] P2 two (after 1, since it edits ship.sh)\n",
            "waits on a shared file",
        ),
        (
            "- [ ] P2 one\n- [ ] P3 three (after 1 and 2)\n",
            "(after 1 and 2) does not parse",
        ),
        // ar-12455: a range this cannot read is denied with how to write it.
        (
            "- [ ] P2 two\n- [ ] P3 three (after 1-2; needs both)\n",
            "holds a range this cannot read",
        ),
    ] {
        let out = untyped(&with(&format!("\n## Phases\n\n- [ ] P1 one\n{bad}")));
        has(&out, &["plan-standard: 1 gap", want]);
    }
    // A plan with no Phases checklist is never run through the parser.
    assert_eq!(untyped(&with("\nThe wait is (after 1) in prose.\n")), "");
}

#[test]
fn a_chain_of_unmarked_phases_passes() {
    assert_eq!(untyped(&with("\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two\n- [ ] P3 three (after 1; needs the parser)\n- [ ] P4 four\n")), "");
    assert_eq!(untyped(&with(&phases(5))), "");
}

#[test]
fn a_plan_without_a_removes_line_is_denied_and_a_kept_old_path_is_told_end_to_end() {
    let out = untyped(
        &P {
            removes: "",
            ..P::default()
        }
        .s(),
    );
    has(
        &out,
        &["plan-standard: 1 gap", "## Changes has no Removes: line"],
    );
    let out = untyped(
        &P {
            removes: "Removes: none",
            ..P::default()
        }
        .s(),
    );
    has(&out, &["Removes: line says"]);
    let out = untyped(&with(
        "\n## Phases\n\n- [ ] P1 keep the old path for now\n- [ ] P2 the rest\n",
    ));
    has(&out, &["plan-standard: 1 gap", "keeps an old path alive"]);
    // A landed or deferred phase is not read.
    assert_eq!(untyped(&with("\n## Phases\n\n- [x] P1 leave a wrapper (#1)\n- [-] P2 keep a shim: deferred, ar-1\n- [ ] P3 the rest\n")), "");
    let out = untyped(&with("\n## Phases\n\n- [x] P2 done (#1)\n- [ ] P1 port it (wrapper for fleet-bench, deleted in P2)\n"));
    has(
        &out,
        &["deleted in P2, which is no open phase of this plan"],
    );
}

#[test]
fn an_edit_that_defers_a_phase_another_waits_on_is_denied_at_edit_time() {
    let h = H::new();
    let plan = h.at(".agent/plans/_live/p.md");
    write(&plan, "# p\n\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs the parser from P1)\n");
    // NEGATIVE CONTROL: P1 deferred while P2 still waits on it.
    has(
        &h.edit(&plan, "- [ ] P1 one", "- [-] P1 one"),
        &["phase 2: (after 1) waits on a deferred phase"],
    );
    // The same deferral with the wait dropped in one MultiEdit passes.
    let e = |o: &str, n: &str| val(vec![("old_string", st(o)), ("new_string", st(n))]);
    let edits = Value::Arr(vec![
        e("- [ ] P1 one", "- [-] P1 one"),
        e(" (after 1; needs the parser from P1)", " (independent)"),
    ]);
    assert_eq!(h.tool("MultiEdit", &plan, vec![("edits", edits)]), "");
    // POSITIVE CONTROL: ticking a phase passes.
    assert_eq!(h.edit(&plan, "- [ ] P1 one", "- [x] P1 one (#1)"), "");
    // A Write that leaves the marker unparseable is denied, under ~/.claude*/plans too.
    let q = h.at(".claude-max/plans/q.md");
    write(&q, "# q\n");
    has(
        &h.write(
            &q,
            "# q\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1)\n",
        ),
        &["names no result it consumes"],
    );
}

#[test]
fn the_edit_time_check_denies_only_a_break() {
    let h = H::new();
    let plan = h.at(".agent/plans/p.md");
    // A plan already failing can be fixed one edit at a time.
    write(&plan, "# p\n\n## Phases\n\n- [-] P1 one\n- [ ] P2 two (after 1; needs it)\n- [ ] P3 three (after 1)\n");
    assert_eq!(
        h.edit(
            &plan,
            "- [ ] P2 two (after 1; needs it)",
            "- [ ] P2 two (independent)"
        ),
        ""
    );
    // A file not yet written is ExitPlanMode's to check; a non-plan path is never read.
    assert_eq!(h.edit(&h.at(".agent/plans/new.md"), "a", "b"), "");
    let notes = h.at("notes.md");
    write(
        &notes,
        "## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs it)\n",
    );
    assert_eq!(h.edit(&notes, "- [ ] P1", "- [-] P1"), "");
    // An old_string the file lacks: the tool refuses the edit, the hook stays out of it.
    write(
        &plan,
        "# p\n\n## Phases\n\n- [ ] P1 one (independent)\n- [ ] P2 two (after 1; needs it)\n",
    );
    assert_eq!(h.edit(&plan, "not in the file", "- [-] P1 one"), "");
}

/// A home whose ~/.claude/plans links to ~/.agent/plans/_live, and its buzzing.md path.
fn live_plan() -> (H, std::path::PathBuf, std::path::PathBuf) {
    let h = H::new();
    let live = h.at(".agent/plans/_live");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::create_dir_all(h.at(".claude")).unwrap();
    std::os::unix::fs::symlink(&live, h.at(".claude/plans")).unwrap();
    let plan = live.join("buzzing.md");
    (h, live, plan)
}

#[test]
fn a_second_plan_written_over_ticked_boxes_is_denied_with_a_fresh_name() {
    let (h, live, plan) = live_plan();
    let old = "# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [x] P2 two (#2)\n- [ ] P3 three\n";
    write(&plan, old);
    let new = "# new\n\n## Phases\n\n- [ ] P1 other\n- [ ] P2 more\n";
    // NEGATIVE CONTROL: a new plan through the session's own path reopens P1 and P2.
    let out = h.write(&h.at(".claude/plans/buzzing.md"), new);
    has(
        &out,
        &[
            "has P1, P2 ticked as landed",
            &format!("write it to {}/.claude/plans/buzzing-2.md", h.home()),
        ],
    );
    assert_eq!(std::fs::read_to_string(&plan).unwrap(), old);
    // The fresh name is free and takes the new plan; a taken one moves the name on.
    assert_eq!(h.write(&live.join("buzzing-2.md"), new), "");
    write(&live.join("buzzing-2.md"), "");
    has(
        &h.write(&plan, "# new\n\n## Phases\n\n- [ ] P1 other\n"),
        &[&format!("write it to {}/buzzing-3.md", live.display())],
    );
    // POSITIVE CONTROL: a revision that keeps the ticked boxes ticked passes, and so does ticking P3.
    assert_eq!(
        h.write(
            &plan,
            &format!("{old}- [ ] P4 four\n").replace("# old", "# old, revised")
        ),
        ""
    );
    assert_eq!(h.edit(&plan, "- [ ] P3 three", "- [x] P3 three (#3)"), "");
}

#[test]
fn an_edit_that_unticks_a_box_is_denied_and_a_done_item_path_is_taken() {
    let (h, live, plan) = live_plan();
    write(
        &plan,
        "# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [x] P2 two (#2)\n- [x] P3 three (#3)\n",
    );
    // An edit that unticks a box is the same fault; a box ticked inside a code fence is no phase.
    has(
        &h.edit(&plan, "- [x] P2 two (#2)", "- [ ] P2 two"),
        &["has P2 ticked"],
    );
    write(
        &plan,
        "# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n\n```\n- [x] P9 example\n```\n",
    );
    assert_eq!(h.edit(&plan, "- [x] P9 example", "- [ ] P9 example"), "");
    // A box with a row mark is matched by it: a step inserted above passes. With none, its number decides.
    write(&plan, "# old\n\n## Phases\n\n- [x] P1 one <!-- row:ar-1 --> (#1)\n- [ ] P2 two <!-- row:ar-2 -->\n");
    assert_eq!(
        h.edit(
            &plan,
            "- [x] P1 one",
            "- [ ] P0 first <!-- row:ar-9 -->\n- [x] P1 one"
        ),
        ""
    );
    write(
        &plan,
        "# old\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n",
    );
    has(
        &h.edit(&plan, "- [x] P1 one", "- [ ] P0 first\n- [x] P1 one"),
        &["has P1 ticked"],
    );
    // A path a done item still names is denied; a path no item names is a new plan like any other.
    write(
        &h.at(".agent/queue/done/2026-12-18/a-ar-1.md"),
        &crate::queue::fixture::text(
            &format!("slug: ar-1\nplan: {}/gone.md\nphases: 1\n", live.display()),
            "P1 one\n",
        ),
    );
    let one = "# new\n\n## Phases\n\n- [ ] P1 other\n";
    has(
        &h.write(&live.join("gone.md"), one),
        &[
            "done items still name the plan path",
            &format!("Write it to {}/gone-2.md", live.display()),
        ],
    );
    assert_eq!(h.write(&live.join("never.md"), one), "");
}

#[test]
fn an_open_phase_sized_l_or_xl_is_denied_and_an_all_s_or_m_plan_passes() {
    let ok = "\n## Phases\n\n- [x] P1 done #size/l (#1)\n- [ ] P2 two #size/s (independent)\n- [ ] P3 three #size/M (independent)\n- [ ] P4 four (independent)\n\n```\n- [ ] P9 example #size/l\n```\n";
    assert_eq!(untyped(&with(ok)), "");
    let out = untyped(&with(
        "\n## Phases\n\n- [ ] P1 one #size/s (independent)\n- [ ] P2 two #size/l (independent)\n",
    ));
    has(
        &out,
        &[
            "plan-standard: 1 gap",
            "is sized L: split it into phases sized S or M",
        ],
    );
    let out = untyped(&with(
        "\n## Phases\n\n- [ ] P1 one #size/XL (independent)\n- [ ] P2 two #size/L\n",
    ));
    has(&out, &["plan-standard: 2 gap", "is sized XL"]);
    assert_eq!(
        untyped(&with(
            "\n## Phases\n\n- [ ] P1 one #size/large-ish (independent)\n"
        )),
        ""
    );
}

#[test]
fn plan_mode_gets_the_rules_without_their_why_and_the_epic_rule_only_where_checked() {
    let h = H::new();
    let out = h.prompt("aninfra", "plan", vec![], &nothing);
    has(
        &out,
        &[
            "Chain: a plan with more than one",
            "Phases: a plan with more than one",
            "Owners: a plan whose",
            "Removes: a plan",
        ],
    );
    for gone in ["Epic:", "## Target", "Depth:", "Why:"] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
    let out = h.prompt("labbed", "plan", vec![], &nothing);
    assert!(out.contains("Epic:") && !out.contains("Why:"), "{out}");
    std::fs::remove_dir_all(h.at(".notes/lab")).unwrap();
    assert!(!h
        .prompt("labbed", "plan", vec![], &nothing)
        .contains("Epic:"));
}

#[test]
fn plan_mode_injects_once_per_session_and_other_modes_get_nothing() {
    let h = H::new();
    let tp = h.at("t.jsonl");
    write(&tp, "");
    let t = || vec![("transcript_path", st(&tp.display().to_string()))];
    let first = h.prompt("aninfra", "plan", t(), &nothing);
    has(&first, &["Plan standard for aninfra."]);
    write(&tp, &first);
    assert_eq!(h.prompt("aninfra", "plan", t(), &nothing), "");
    assert_eq!(h.prompt("aninfra", "default", vec![], &nothing), "");
}

#[test]
fn plan_mode_on_a_board_shows_the_overlap_shortlist_and_says_nothing_when_there_is_none() {
    let h = H::new();
    let p = |q: &str| vec![("prompt", st(q))];
    let near = |sim: &'static str, q: &str| h.prompt("labbed", "plan", p(q), &fake(sim, SYS));
    let out = near(
        r#"[{"id":"lb-1","percent":90,"kind":"row","owner":"agent","text":"fix a lobby"},{"id":"lb-7","percent":12,"kind":"epic"}]"#,
        "build a lobby the player can open",
    );
    has(
        &out,
        &[
            "closest to this prompt",
            "lb-1 (agent, 90%): fix a lobby",
            "lb-7 (epic, 12%)",
        ],
    );
    // No shortlist, an empty one or an empty prompt: the rules, no rows.
    for out in [
        h.prompt("labbed", "plan", p("build a lobby"), &nothing),
        near("[]", "build a lobby"),
        near(r#"[{"id":"lb-1"}]"#, ""),
    ] {
        assert!(
            out.contains("Plan standard for labbed") && !out.contains("closest to this prompt"),
            "{out}"
        );
    }
    // More than 8 rows are cut to 8; an empty id is dropped and a missing percent prints 0.
    let twelve = format!(
        "[{}]",
        (10..22)
            .map(|i| format!(r#"{{"id":"lb-{i}","percent":50,"kind":"row"}}"#))
            .collect::<Vec<_>>()
            .join(",")
    );
    let out = h.prompt(
        "labbed",
        "plan",
        p("build a lobby"),
        &move |a: &[&str]| a.contains(&"similar").then(|| twelve.clone()),
    );
    assert!(out.contains("lb-17 (") && !out.contains("lb-18 ("), "{out}");
}

#[test]
fn the_overlap_shortlist_drops_an_empty_id_and_a_session_that_saw_the_standard_gets_nothing() {
    let h = H::new();
    let near = |sim: &'static str, q: &str| {
        h.prompt("labbed", "plan", vec![("prompt", st(q))], &fake(sim, SYS))
    };
    let out = near(
        r#"[{"id":"","percent":5},{"id":"lb-99","kind":"plan"}]"#,
        "build a lobby",
    );
    assert!(
        out.contains("lb-99 (plan, 0%)") && !out.contains("-  ("),
        "{out}"
    );
    // A session that already has the plan standard in its transcript gets nothing.
    write(&h.at("t.jsonl"), "Plan standard for labbed.\n");
    let seen = vec![
        ("prompt", st("x lobby")),
        (
            "transcript_path",
            st(&h.at("t.jsonl").display().to_string()),
        ),
    ];
    assert_eq!(h.prompt("labbed", "plan", seen, &fake("[]", SYS)), "");
}

#[test]
fn a_project_with_a_board_needs_an_epic_line_naming_an_epic_row() {
    let h = H::new();
    let gate = |plan: &str| h.gate("labbed", plan, &fake("", SYS));
    has(&gate(&base()), &["No epic: <id> line"]);
    assert_eq!(gate(&format!("epic: lb-1\n\n{}", base())), "");
    // A story, a missing id, a line in a code fence.
    has(
        &gate(&format!("epic: lb-2\n\n{}", base())),
        &["epic: lb-2 is not an epic( row"],
    );
    has(
        &gate(&format!("epic: lb-999\n\n{}", base())),
        &["epic: lb-999 is not an epic( row"],
    );
    has(
        &gate(&format!("```\nepic: lb-1\n```\n\n{}", base())),
        &["No epic: <id> line"],
    );
    // An example checklist in a fence is no second phase, so a standing epic may stand.
    assert_eq!(
        gate(&format!(
            "epic: lb-1\n\n{}\n## Phases\n\n- [ ] one\n\n```\n- [ ] a\n- [ ] b\n```\n",
            base()
        )),
        ""
    );
}

#[test]
fn a_plan_with_phases_needs_a_feature_epic_and_a_one_phase_checklist_may_name_a_standing_one() {
    let h = H::new();
    let gate = |plan: String| h.gate("labbed", &plan, &fake("", SYS));
    has(
        &gate(format!("epic: lb-1\n\n{}", with(&phases(1)))),
        &["epic: lb-1 is a standing"],
    );
    assert_eq!(gate(format!("epic: lb-3\n\n{}", with(&phases(1)))), "");
    assert_eq!(
        gate(format!(
            "epic: lb-1\n\n{}",
            with("\n## Phases\n\n- [ ] the task\n")
        )),
        ""
    );
}

#[test]
fn no_lab_sheets_or_no_board_skips_the_epic_check() {
    let h = H::new();
    assert_eq!(h.gate("untyped", &base(), &nothing), "");
    std::fs::remove_dir_all(h.at(".notes/lab")).unwrap();
    assert_eq!(h.gate("labbed", &base(), &nothing), "");
}

#[test]
fn a_plan_changing_script_tree_code_needs_an_owners_line_naming_a_real_owner() {
    let changes = |adds: &'static str, owners: &'static str| {
        P {
            adds,
            owners,
            ..P::default()
        }
        .s()
    };
    for (adds, want) in [
        (
            "`.local/bin/foo` (20 lines).",
            ".local/bin/foo but ## Reviewed has no Owners: line",
        ),
        ("`.local/lib/foo.sh`.", "names .local/lib/foo.sh"),
        (
            "`~/.dotfiles-private/.local/bin/foo`.",
            "names .local/bin/foo",
        ),
        ("a helper in .local/bin (30 lines).", "names .local/bin but"),
    ] {
        let out = untyped(&changes(adds, ""));
        has(&out, &["plan-standard: 1 gap", "## Changes names", want]);
    }
    let foo = "`.local/bin/foo`.";
    for ok in [
        "- Owners: `kinds`, .local/src/fleet/src/queue/add.rs",
        "- Owners: none: rg -n \"my_fact\" .local/bin",
        "- Owners: `kinds`, holds",
    ] {
        assert_eq!(untyped(&changes(foo, ok)), "", "{ok}");
    }
    has(
        &untyped(&changes(foo, "- Owners: kinds, no-such-row")),
        &["Owners: line names no-such-row, no row key or writer file"],
    );
    has(
        &untyped(&changes("one doc row.", "- Owners: no-such-row")),
        &["Owners: line names no-such-row"],
    );
    // A docs-only plan needs none, and a home with no fact-owners leaves the check off.
    let docs = changes("`.local/src/docs/planning.md` (4 lines).", "");
    assert_eq!(untyped(&docs), "");
    assert_eq!(H::new().gate("untyped", &changes(foo, ""), &nothing), "");
    // A fact-owners that prints nothing (a broken owners.json) refuses a plan the check applies to.
    let h = H::new();
    write(&h.at(".local/bin/fact-owners"), "");
    for plan in [changes(foo, ""), changes(foo, "- Owners: `kinds`")] {
        has(
            &h.gate("untyped", &plan, &nothing),
            &["names printed no names", "owners.json"],
        );
    }
    assert_eq!(h.gate("untyped", &docs, &nothing), "");
}

#[test]
fn a_plan_changing_code_without_a_rejected_line_is_denied() {
    let out = untyped(
        &P {
            adds: "`src/foo.ts` (20 lines).",
            rejected: "",
            ..P::default()
        }
        .s(),
    );
    has(
        &out,
        &[
            "plan-standard: 1 gap",
            "## Changes names src/foo.ts but ## Approach has no filled Rejected: line",
        ],
    );
    assert_eq!(
        untyped(
            &P {
                adds: "`src/foo.ts`.",
                ..P::default()
            }
            .s()
        ),
        ""
    );
}

fn lb(title: &str, overlap: &str, sim: &'static str, systems: &'static str) -> String {
    H::new().gate("labbed", &proposal(title, overlap), &fake(sim, systems))
}

#[test]
fn an_epic_new_proposal_passes_once_its_shortlist_is_named_on_overlap() {
    let sim = r#"[{"id":"lb-1","percent":40,"text":"x","kind":"row","owner":"human"},{"id":"","percent":30},{"id":"lb-2","percent":35,"text":"z","kind":"row","owner":"agent"}]"#;
    assert_eq!(
        lb(
            LOBBY,
            "lb-1 is the ci standing epic, lb-2 a ci story.",
            sim,
            SYS
        ),
        ""
    );
    let out = lb(LOBBY, "lb-1 is other work.", sim, SYS);
    has(
        &out,
        &[
            "plan-standard: 1 gap",
            "Overlap: under ## Reviewed does not name these rows",
            "lb-2 (agent, 35%): z",
        ],
    );
    assert!(!out.contains("lb-1 (human"));
    // An Overlap: line above ## Reviewed is not read.
    let above = format!(
        "epic: new {LOBBY}\n\nOverlap: lb-2 is other work.\n\n{}",
        base()
    );
    has(
        &H::new().gate("labbed", &above, &fake(sim, SYS)),
        &["Overlap: under ## Reviewed does not name"],
    );
}

#[test]
fn an_epic_new_proposal_needs_a_listed_system_no_priority_and_a_feature_title() {
    has(
        &lb("epic(gameplay): school days", "none.", "[]", SYS),
        &["names epic(gameplay), no system of labbed: one of ci,ui"],
    );
    has(
        &lb(&format!("{LOBBY} #low"), "none.", "[]", SYS),
        &["carries a priority, which notes refuses on an epic"],
    );
    assert_eq!(lb(LOBBY, "none.", "[]", SYS), "");
    has(
        &lb("epic(ui): ui to standard", "none.", "[]", SYS),
        &["title, which notes and project-stage-check file"],
    );
    has(
        &lb("epic(ui) a lobby", "none.", "[]", SYS),
        &["is no epic(<system>): <outcome>"],
    );
    has(&lb(LOBBY, "none.", "[]", ""), &["printed no system list"]);
    has(&lb(LOBBY, "none.", "", SYS), &["printed no shortlist"]);
}

#[test]
fn a_plan_naming_another_projects_epic_is_checked_for_that_project() {
    let h = H::new();
    let gate = |plan: String| h.gate("untyped", &plan, &fake("[]", SYS));
    let out = gate(format!("epic: ot-2\n\n{}", base()));
    has(
        &out,
        &["gap(s) for other", "epic: ot-2 is not an epic( row"],
    );
    assert_eq!(gate(format!("epic: ot-1\n\n{}", base())), "");
    // A fenced example above the real line is no epic.
    assert_eq!(
        gate(format!("```\nepic: ot-2\n```\nepic: ot-1\n\n{}", base())),
        ""
    );
    // Overlap lists other work, so with no epic: line it does not move an exempt project onto a board.
    assert_eq!(
        gate(
            P {
                overlap: "ot-1 checked, unrelated.",
                ..P::default()
            }
            .s()
        ),
        ""
    );
}

#[test]
fn an_epic_new_whose_overlap_rows_are_another_projects_is_checked_on_that_board() {
    let h = H::new();
    let gate = |title: &str, o: &str| h.gate("labbed", &proposal(title, o), &fake("[]", SYS));
    assert_eq!(
        gate(
            "epic(gameplay): a lobby the player can open",
            "ot-1 is the epic it grows."
        ),
        ""
    );
    has(
        &gate("epic(gameplay): a lobby the player can open", "none."),
        &["no system of labbed: one of ci,ui; labbed is this session's board"],
    );
    has(
        &gate(
            "epic(gameplay): a lobby the player can open",
            "ot-1 and lb-2 are other work.",
        ),
        &["no system of labbed"],
    );
    // A line inside a code fence is no proposal.
    has(
        &h.gate(
            "labbed",
            &format!("```\nepic: new {LOBBY}\n```\n\n{}", base()),
            &fake("[]", SYS),
        ),
        &["No epic: <id> line"],
    );
}

#[test]
fn an_overlap_id_filed_under_another_code_is_read_by_the_board_it_sits_on() {
    // ot-7 was filed on other but sits on labbed's sheet now (ar-5278 on home-config): labbed's
    // shortlist holds it, and naming it keeps the plan on labbed, never on the session's board.
    let sim = r#"[{"id":"lb-2","percent":35,"text":"z","kind":"row","owner":"agent"},{"id":"ot-7","percent":30,"text":"plan p serves ot-7: y","kind":"plan","owner":"human"}]"#;
    // The feed also lists ot-7's dropped copy on other, the board it moved from.
    let feed = r#"{"rows":[{"id":"lb-2","project":"labbed","state":"open"},{"id":"ot-7","project":"other","state":"done"},{"id":"ot-7","project":"labbed","state":"open"}]}"#;
    let tools = fake(sim, SYS);
    let run = move |a: &[&str]| match a {
        ["timeout", _, "notes", "board", ..] => Some(feed.to_string()),
        _ => tools(a),
    };
    let plan = proposal(LOBBY, "lb-2 a ci story, ot-7 a recovery plan.");
    let h = H::new();
    assert_eq!(h.gate("other", &plan, &run), "");
    // With no feed the code still reads it: other, so the plan is checked there and denied.
    has(
        &h.gate("other", &plan, &fake(sim, SYS)),
        &["no system of other"],
    );
}

#[test]
fn an_open_phase_naming_another_boards_project_is_denied_one_plan_per_board() {
    let h = H::new();
    let gate = |phs: &str| {
        h.gate(
            "labbed",
            &format!("epic: lb-1\n\n{}\n## Phases\n\n{phs}", base()),
            &fake("[]", SYS),
        )
    };
    has(&gate("- [ ] P1 (independent) other: the board edits\n"), &["phase \"P1 (independent) other: the board edits\" changes other: split it into its own plan on the other board"]);
    // Its own project, a done phase, a word that is no project and a fenced example pass.
    for ok in [
        "- [ ] P1 (independent) labbed: edits\n```\n- [ ] P9 other: example\n```\n",
        "- [x] P1 other: done (#1)\n",
        "- [ ] P1 ci: the gate\n",
        "- [ ] P1 sibling: edits\n",
    ] {
        assert_eq!(gate(ok), "", "{ok}");
    }
    // No P<n> label, or a capitalized name, is still the other board.
    has(
        &gate("- [ ] other: the board edits\n"),
        &["changes other: split it"],
    );
    has(
        &gate("- [ ] P1a Other: the board edits\n"),
        &["changes other:"],
    );
}

#[test]
fn a_missing_doc_an_empty_plan_or_no_input_fails_open() {
    let h = H::new();
    assert_eq!(h.gate("aninfra", "", &nothing), "");
    assert_eq!(h.ask(&Value::Null, &nothing), "");
    std::fs::remove_file(h.at(".local/src/docs/planning.md")).unwrap();
    assert_eq!(h.gate("aninfra", &base(), &nothing), "");
}
