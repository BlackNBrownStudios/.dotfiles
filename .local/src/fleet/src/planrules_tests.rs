use super::*;
use fleet_base::json;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn removes_names_items_or_none_with_a_reason() {
    // POSITIVE CONTROLS: items, a bullet, a label after a sentence, bold, a bare path, a list, none with a reason.
    for ok in [
        "Removes: the old reader in foo.sh (40 lines).",
        "- Removes: `bar.sh`, folded into baz.",
        "Adds: about 80 lines. Removes: the duplicate loop in gates.sh.",
        "**Removes:** the shim.",
        "Removes: `docs/old.md`",
        "Removes:\n\n- the old reader in foo.sh\n- its test",
        "Removes: None: one new doc row, nothing replaced.",
        "Removes: nothing, the row is new and replaces no reader.",
    ] {
        assert_eq!(removes_gap(ok), None, "{ok}");
    }
    // NEGATIVE CONTROLS: no line, a label only in backticks, a fence or another section.
    for none in [
        "",
        "It reads the `Removes:` line.",
        &section("## Changes\n\n```\nRemoves: an example.\n```\n", "Changes"),
        &section(
            "## Changes\n\n## Notes\n\nRemoves: the old reader.\n",
            "Changes",
        ),
    ] {
        assert!(
            removes_gap(none)
                .unwrap()
                .contains("## Changes has no Removes: line"),
            "{none}"
        );
    }
    for bad in [
        "Removes: nothing.",
        "Removes: none",
        "Removes: none: n/a",
        "Removes: NONE: n/a",
        "Removes: n/a",
    ] {
        assert!(
            removes_gap(bad).unwrap().contains("Removes: line says"),
            "{bad}"
        );
    }
    assert!(removes_gap("Removes:")
        .unwrap()
        .contains("Removes: line is empty"));
}

#[test]
fn an_open_phase_keeping_an_old_path_alive_is_a_gap_unless_it_names_its_caller_and_deleter() {
    let open = s(&["P1 x", "P2 the rest"]);
    for bad in [
        "P1 port the verb, leave a one-line wrapper",
        "P1 move the reader, keep the old one behind a shim",
        "P1 add a compat layer for v1 callers",
        "P1 fall back to bash when the binary is absent",
        "P1 keep the old path for now",
        "P1 port depth 2 helpers",
        "P1 keep the wrapper, delete the shim",
        "P1 keep a wrapper, deleted in P2",
    ] {
        let g = kept_path_gap(bad, &open).unwrap_or_default();
        assert!(
            g.contains("keeps an old path alive")
                && g.contains("(wrapper for <caller>, deleted in P<n>)"),
            "{bad}: {g}"
        );
    }
    // POSITIVE CONTROLS: the named form, a removal, a negation, a word that only starts like one, quoted text.
    for ok in [
        "P1 port the verb (wrapper for fleet-bench, deleted in P2)",
        "P1 drop the shim",
        "P1 the bash fallback is deleted",
        "P1 port it with no wrapper",
        "P1 make the parser compatible with v2",
        "P1 rename `fallback_path`",
        "P1 the line \"keep the old\" goes in the doc",
    ] {
        assert_eq!(kept_path_gap(ok, &open), None, "{ok}");
    }
    // The deleting phase must be another open phase of this plan.
    let g = kept_path_gap("P1 port it (wrapper for fleet-bench, deleted in P7)", &open).unwrap();
    assert!(
        g.contains("deleted in P7, which is no open phase of this plan"),
        "{g}"
    );
    let g = kept_path_gap("P1 port it (wrapper for fleet-bench, deleted in P1)", &open).unwrap();
    assert!(g.contains("deleted in P1, which is this phase"), "{g}");
}

fn rejected_gap(changes: &str, line: &str) -> Option<String> {
    let plan = format!("## Changes\n\nAdds: {changes}\n\n## Approach\n\n{line}\n");
    code_named(changes, &touched(changes)).filter(|_| !rejected_named(&plan))
}

#[test]
fn code_in_changes_needs_a_filled_rejected_line() {
    for l in [
        "",
        "Rejected:",
        "Rejected: none",
        "Rejected: none: this is the only way",
        "Rejected: n/a",
    ] {
        assert_eq!(
            rejected_gap("`src/foo.ts` (20 lines).", l).as_deref(),
            Some("src/foo.ts"),
            "{l}"
        );
    }
    assert_eq!(
        rejected_gap(
            "`src/foo.ts`.",
            "Rejected: a null guard at the caller, which leaves the bad write."
        ),
        None
    );
    assert_eq!(
        rejected_gap(
            "`src/foo.ts`.",
            "Rejected:\n\n- a retry, which hides the race"
        ),
        None
    );
}

#[test]
fn code_is_read_by_its_extension_or_place_and_docs_or_data_need_no_rejected_line() {
    // Code by its extension, or by its place when it has none.
    for l in [
        ".zshrc.d/x.zsh",
        "game/Player.gd",
        "web/App.vue",
        "src/main.cpp",
        ".githooks/pre-commit",
        "scripts/release/deploy",
    ] {
        assert_eq!(
            rejected_gap(&format!("a guard in `{l}`."), "").as_deref(),
            Some(l)
        );
    }
    // Docs or data need none, in the script tree too, but code beside it does.
    for l in [
        "docs/foo.md",
        "scripts/README.md",
        ".githooks/sensitive-tokens.txt",
        "app/config.json",
        "~/.claude/transcripts/archive",
        ".local/src/agent-queue/docs/contract.md",
        ".local/src/hub-core/prose-fields.txt",
    ] {
        assert_eq!(rejected_gap(&format!("`{l}` (4 lines)."), ""), None, "{l}");
    }
    assert_eq!(
        rejected_gap(
            "`.local/src/hub-core/prose-fields.txt`, `.local/bin/foo`.",
            ""
        )
        .as_deref(),
        Some(".local/bin/foo")
    );
}

#[test]
fn the_chain_rule_reads_sentences_that_run_phases_in_one_session() {
    let hit = one_session("Run with /one-shot, one phase after another in this session.");
    assert_eq!(
        hit.as_deref(),
        Some("Run with /one-shot, one phase after another in this session")
    );
    assert!(
        one_session("All of this is harness work, run attended in a single session.").is_some()
    );
    // Words that run nothing, a quote, a code fence and a negation pass.
    for ok in [
        "Answers given in this session: none.\nP1 was built in this session.",
        "The old text said \"Run phases back to back in this session\".",
        "```\nrun it all in this session\n```",
        "Never run phases in this session; file them as a chain.",
    ] {
        assert_eq!(one_session(&unfenced(ok)), None, "{ok}");
    }
}

#[test]
fn owners_reads_its_line_wrapped_bulleted_or_none_and_names_the_fault() {
    let known = s(&["kinds", ".local/src/fleet/src/queue/add.rs", "holds"]);
    let gap = |reviewed: &str| {
        owners_gap(
            owners_line(&format!("## Reviewed\n\n- Overlap: x\n{reviewed}")),
            &known,
            None,
        )
    };
    for ok in [
        "- Owners: `kinds`, .local/src/fleet/src/queue/add.rs",
        "- Owners: none: rg -n \"my_fact\" .local/bin",
        "- Owners: kinds\n  .local/src/fleet/src/queue/add.rs.",
        "- Owners: kinds\n\nAn unlabelled paragraph, no-such-row.",
    ] {
        assert_eq!(gap(ok), None, "{ok}");
    }
    assert!(gap("- Owners: kinds, no-such-row")
        .unwrap()
        .contains("Owners: line names no-such-row, no row key"));
    assert!(gap("- Owners: kinds landed")
        .unwrap()
        .contains("Owners: line names landed,"));
    assert!(!gap("- Owners: kinds, no-such-row")
        .unwrap()
        .contains("kinds,"));
    for l in ["- Owners: none: nobody owns it", "- Owners: none:"] {
        assert!(gap(l).unwrap().contains("a none: names the search"), "{l}");
    }
    assert!(gap("- Owners:  ")
        .unwrap()
        .contains("Owners: line is empty"));
    // No line: a gap only when Changes names script-tree code; a line in a code fence is no line.
    assert!(owners_gap(
        owners_line("## Reviewed\n\n```\nOwners: kinds\n```\n"),
        &known,
        Some(".local/bin/foo")
    )
    .unwrap()
    .contains("has no Owners: line"));
    assert_eq!(owners_gap(None, &known, None), None);
}

#[test]
fn touched_reads_script_tree_paths_in_changes_and_not_its_docs() {
    assert_eq!(touched("`.local/bin/foo` (20 lines)."), [".local/bin/foo"]);
    assert_eq!(
        touched("`~/.dotfiles-private/.local/bin/foo`."),
        [".local/bin/foo"]
    );
    assert_eq!(
        touched("a helper in .local/bin (30 lines)."),
        [".local/bin"]
    );
    assert_eq!(
        touched("a script in `.local/src/notes-cli/x.rs`."),
        [".local/src/notes-cli/x.rs"]
    );
    assert!(touched("`.local/src/docs/planning.md` (4 lines).").is_empty());
}

#[test]
fn an_overlap_gap_names_each_shortlist_row_the_plan_leaves_out_inline() {
    let sim = |t: &str| json::parse(t).unwrap().items().to_vec();
    let plan = |o: &str| {
        format!("## Reviewed\n\n- Overlap: {o}\n- Existing: lb-2 is read here, not on Overlap.\n")
    };
    let two = sim(
        r#"[{"id":"lb-1","percent":40,"text":"x","kind":"row","owner":"human"},{"id":"","percent":30},{"id":"lb-2","percent":35,"text":"z","kind":"row","owner":"agent"}]"#,
    );
    assert_eq!(
        overlap_gap(&two, &plan("lb-1 and lb-2 are other work."), "labbed"),
        None
    );
    let g = overlap_gap(&two, &plan("lb-1 is other work."), "labbed").unwrap();
    assert!(
        g.contains("Overlap: under ## Reviewed does not name these rows")
            && g.contains("lb-2 (agent, 35%): z"),
        "{g}"
    );
    assert!(!g.contains("lb-1 (human"));
    // Rows, epics and plans all need naming; a long text is cut at 100 characters.
    let long = "w".repeat(130);
    let all = sim(&format!(
        r#"[{{"id":"lb-7","percent":12,"kind":"epic"}},{{"id":"lb-8","percent":14,"kind":"plan","text":"{long}"}},{{"id":"lb-7","percent":11,"kind":"plan"}}]"#
    ));
    let g = overlap_gap(&all, &plan("none."), "labbed").unwrap();
    assert!(
        g.contains(&format!(
            "lb-7 (epic, 12%); lb-8 (plan, 14%): {}...",
            "w".repeat(100)
        )),
        "{g}"
    );
    assert!(!g.contains(&"w".repeat(101)));
}

#[test]
fn an_epic_new_title_needs_a_system_no_priority_and_a_feature_outcome() {
    assert_eq!(
        epic_title_gaps("epic(ui): a lobby the player can open"),
        (Some("ui".into()), vec![])
    );
    let g = epic_title_gaps("epic(ui): a lobby the player can open #low").1;
    assert!(g[0].contains("carries a priority, which notes refuses on an epic"));
    // a priority is a whole tag in any case, whatever punctuation ends it
    for tag in ["#High", "#high."] {
        let g = epic_title_gaps(&format!("epic(ui): a lobby the player can open {tag}")).1;
        assert!(
            g.iter().any(|g| g.contains("carries a priority")),
            "{tag}: {g:?}"
        );
    }
    // NEGATIVE CONTROL: a word that only opens like a priority is none
    assert!(
        epic_title_gaps("epic(ui): a lobby the player can open #highest")
            .1
            .is_empty()
    );
    assert!(epic_title_gaps("epic(ui): ui to standard").1[0]
        .contains("title, which notes and project-stage-check file"));
    let (sys, g) = epic_title_gaps("epic(ui) a lobby");
    assert!(sys.is_none() && g[0].contains("is no epic(<system>): <outcome>"));
}

#[test]
fn a_phase_project_is_the_name_before_the_first_colon_lowercased() {
    for (ph, want) in [
        ("P1 (independent) other: the board edits", Some("other")),
        ("other: the edits", Some("other")),
        ("P1a Other: the edits", Some("other")),
        ("P1 plain words", None),
    ] {
        assert_eq!(phase_project(ph).as_deref(), want, "{ph}");
    }
}

#[test]
fn reopened_lists_ticked_boxes_a_write_leaves_open_matched_by_row_mark_else_place() {
    let cur = "## Phases\n\n- [x] P1 one (#1)\n- [x] P2 two (#2)\n- [ ] P3 three\n";
    assert_eq!(
        reopened(cur, "## Phases\n\n- [ ] P1 other\n- [ ] P2 more\n"),
        ["P1", "P2"]
    );
    assert!(reopened(cur, &format!("{cur}- [ ] P4 four\n")).is_empty());
    assert_eq!(reopened(cur, &cur.replace("- [x] P2", "- [ ] P2")), ["P2"]);
    // A box ticked inside a code fence is no phase.
    assert!(reopened(
        "## Phases\n\n- [ ] P2\n\n```\n- [x] P9 example\n```\n",
        "## Phases\n\n- [ ] P2\n"
    )
    .is_empty());
    // A row mark matches by id, so a step inserted above passes; with no mark the place decides.
    let marked = "## Phases\n\n- [x] P1 one <!-- row:ar-1 -->\n- [ ] P2 two\n";
    assert!(reopened(
        marked,
        "## Phases\n\n- [ ] P0 first <!-- row:ar-9 -->\n- [x] P1 one <!-- row:ar-1 -->\n"
    )
    .is_empty());
    assert_eq!(
        reopened(
            "## Phases\n\n- [x] P1 one\n",
            "## Phases\n\n- [ ] P0 first\n- [x] P1 one\n"
        ),
        ["P1"]
    );
}

#[test]
fn a_phase_that_lands_an_open_pr_needs_a_merges_line_that_names_prs_in_full() {
    let gap = |plan: &str, phases: &[&str]| merges_gap(plan, &s(phases));
    let none = gap("# P\n", &["Land infra #2904, then #2976"]).unwrap();
    assert!(none.contains("no merges: line"), "{none}");
    assert!(gap("# P\n", &["fix the gate", "ci: merge the green PR o/r#7"]).is_some());
    assert_eq!(
        gap(
            "# P\nmerges: k/infra#2904 k/infra#2976\n",
            &["Land infra #2904"]
        ),
        None
    );
    assert_eq!(gap("merges: none\n", &["Land infra #2904"]), None);
    let odd = gap("merges: infra#2904\n", &[]).unwrap();
    assert!(odd.contains("infra#2904"), "{odd}");
    // NEGATIVE CONTROLS: a tag, a PR that is no landing, a number far from the verb
    for ph in [
        "land the gate #size/m",
        "fix what #7 broke",
        "merge the two loops into one helper as the review of #7 said",
        "merging notes #7",
    ] {
        assert_eq!(gap("# P\n", &[ph]), None, "{ph}");
    }
}
