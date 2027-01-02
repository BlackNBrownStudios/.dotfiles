//! The whole brief a start opens on, by the kind of item, its tags and its harness.

use super::tests::said;

/// The whole brief of an item that is at no PR yet.
fn worked(it: &str, harness: &str) -> String {
    said(it, harness, |s| s.brief().unwrap())
}

fn has(out: &str, parts: &[&str]) {
    for p in parts {
        assert!(out.contains(p), "no {p:?} in {out}");
    }
}

fn lacks(out: &str, parts: &[&str]) {
    for p in parts {
        assert!(!out.contains(p), "{p:?} in {out}");
    }
}

const ESCALATION: &str = "this is its escalation: before any fix, do the root-cause pass";

#[test]
fn a_red_merges_its_own_pr_by_fix_red_and_only_a_later_try_is_its_escalation() {
    let red = worked(
        r#"{"slug":"r","task":"fix r","tags":"red cause:ab12"}"#,
        "claude",
    );
    assert!(red.starts_with("/one-shot fix r\n"), "{red}");
    has(
        &red,
        &[
            "read ~/.claude/skills/fix-red/SKILL.md first",
            "Merge with agent-land <N>",
        ],
    );
    lacks(&red, &["--pr-only", ESCALATION, "This is tier 3"]);
    let again = worked(
        r#"{"slug":"r2","task":"fix r","tags":"red cause:ab12 escalate retry:r"}"#,
        "claude",
    );
    has(&again, &[ESCALATION]);
    lacks(
        &again,
        &["this is its cause item", "this is its final item"],
    );
    // NEGATIVE CONTROL: a plain item hears nothing of reds
    let plain = worked(r#"{"slug":"p","task":"fix p","tags":"ui tier2"}"#, "claude");
    lacks(&plain, &["fix-red", ESCALATION]);
}

#[test]
fn a_cause_item_names_each_earlier_fix_and_an_alert_its_own_rule() {
    let s = fleet_base::test_util::calls::Script::new();
    s.ok(
        "--backs ef56",
        "ar-1\to/r#5\tT1\nar-3\t-\tT2\nprobe\t/st/links.out\n",
    )
    .ok("--backs", "");
    let watch = worked(
        r#"{"slug":"r3","task":"check(watch): links tripped since x","tags":"red cause:ef56 cause","queued":"2026-12-10T00:00:00.123Z"}"#,
        "claude",
    );
    assert_eq!(
        s.log(),
        ["fleet-triage triage --backs ef56 1796860800 links"]
    );
    has(&watch, &[
        "came back after each earlier close: o/r#5 (item ar-1, finished T1), no merge, it cleared (item ar-3, finished T2). So this is its cause item",
        "(fix-red step 5); the probe output now is in /st/links.out. Before any fix",
    ]);
    lacks(&watch, &["for an alert"]);
    let alert = worked(
        r#"{"slug":"r4","task":"check(alert): Drift on h1","tags":"red cause:ab9f cause","queued":"2026-12-10T00:00:00Z"}"#,
        "claude",
    );
    has(
        &alert,
        &[
            "for an alert, its rule's for: duration or threshold",
            "each earlier close (fleet-bench reds lists them, cause:ab9f)",
        ],
    );
    lacks(&alert, &["the probe output now"]);
}

#[test]
fn a_final_item_carries_what_each_earlier_try_recorded() {
    let s = fleet_base::test_util::calls::Script::new();
    s.ok(
        "agent-queue show f1",
        r#"{"slug":"f1","note":"tried\na","cancel_why":"the cron never ran"}"#,
    )
    .on("agent-queue show", 1, "", "");
    let out = worked(
        r#"{"slug":"f3","task":"fix f last","tags":"red cause:gh78 final retry:f1,f2"}"#,
        "claude",
    );
    has(&out, &[
        "so this is its final item: triage queues none after it. What each earlier item found: f1: tried a the cron never ran; f2: nothing recorded.",
        "close this item with agent-queue move f3 done --status cancelled --why",
    ]);
    lacks(&out, &[ESCALATION]);
}

#[test]
fn a_pr_the_human_approves_stops_open_with_its_reviewer_and_owner() {
    for (tag, head, reviewer) in [
        (
            "legal-pr tier2",
            "docs(docs): terms",
            "compliance-counsel agent",
        ),
        (
            "auth-pr tier3",
            "feat(web): a login page",
            "Review: security-engineer and /code-review high",
        ),
    ] {
        let it = |tags: &str| format!(r#"{{"slug":"ap","task":"{head}","tags":"{tags}"}}"#);
        let out = worked(&it(tag), "claude");
        assert!(
            out.starts_with(&format!("/one-shot --pr-only {head}\n")),
            "{out}"
        );
        has(
            &out,
            &[
                reviewer,
                "pr=<owner>/<repo>#<N> pr_owner=human; agent-queue move ap review",
            ],
        );
        lacks(&out, &["Merge with agent-land"]);
        // NEGATIVE CONTROL: without the tag the same text merges its own PR
        let out = worked(&it("tier2"), "claude");
        has(&out, &["Merge with agent-land <N>"]);
        lacks(&out, &["--pr-only", "pr_owner=human", reviewer]);
    }
}

#[test]
fn a_tier_3_item_merges_behind_the_red_fix_gate_or_stops_at_its_pr_headless() {
    let it = r#"{"slug":"x","task":"fix the gate","tags":"tier3"}"#;
    let pane = worked(it, "claude");
    has(&pane, &["This is tier 3 (harness or tooling)"]);
    lacks(&pane, &["--pr-only"]);
    // a headless harness cannot run that gate's review
    let run = worked(it, "codex");
    has(&run, &["follow it with --pr-only for this task"]);
    lacks(&run, &["This is tier 3", "Merge with agent-land"]);
    // its run is gone once it stops, so it waits for its checks and moves to review on green alone (ar-13459)
    has(
        &run,
        &[
            "timeout 65m agent-land <N> --checks-only",
            "Exit 0 is green: agent-queue move x review",
            "A red your diff caused is yours",
            "schedules-sync prs <owner>/<repo> --branch <branch> --checks",
        ],
    );
    lacks(&run, &["When the PR is open, its body"]);
    lacks(&pane, &["--checks-only"]);
    // NEGATIVE CONTROL
    let t2 = worked(r#"{"slug":"x","task":"fix it","tags":"tier2"}"#, "claude");
    lacks(&t2, &["This is tier 3"]);
}

#[test]
fn a_headless_brief_reads_the_skill_and_files_its_ask_where_a_pane_asks_here() {
    let it = r#"{"slug":"x","task":"Fix the menu","tags":"tier1"}"#;
    let run = worked(it, "codex");
    assert!(
        run.starts_with("Read ~/.claude/skills/one-shot/SKILL.md and follow it for this task:"),
        "{run}"
    );
    let (ask, land) = (
        "agent-ask post --task x (your recommendation in --recommend) and stop",
        "Run agent-land in the foreground",
    );
    has(&run, &["pr=<owner/repo#N>", ask, land]);
    lacks(&run, &["/one-shot Fix", "ask it here"]);
    // NEGATIVE CONTROL: a watched pane takes the slash command and the question
    let pane = worked(it, "claude");
    has(&pane, &["/one-shot Fix the menu", "ask it here"]);
    lacks(&pane, &[ask, land]);
}

#[test]
fn a_headless_plan_item_posts_its_plan_as_an_approval_ask_and_stops() {
    let it = r#"{"slug":"p","task":"Think","mode":"plan","tags":"tier1"}"#;
    let out = worked(it, "codex");
    assert!(
        out.starts_with("This is a plan item: plan first, and change nothing"),
        "{out}"
    );
    has(
        &out,
        &[
            "Write it to ~/.claude/plans/p.md",
            "agent-ask post --kind approval",
            "Post it with --task p and stop",
            "Read ~/.claude/skills/one-shot/SKILL.md and follow it",
        ],
    );
}

#[test]
fn a_handed_off_item_reads_its_note_first_and_a_parked_pr_only_an_awaited_one() {
    let out = worked(
        r#"{"slug":"x","task":"t","tags":"tier1","handoff":"/p/x.md","salvage":"feat/menu@abc123"}"#,
        "claude",
    );
    let note = out.find("(agent-queue handoff): read /p/x.md first");
    let work = out.find("on branch feat/menu at abc123 on origin");
    assert!(note.is_some() && note < work, "{out}");
    let parked = |owner: &str, more: &str| {
        format!(
            r#"{{"slug":"x","task":"t","tags":"tier1","pr":"o/r#42","pr_owner":"{owner}","{owner}_tries":"1 abc","handoff":"/p/l.md"{more}}}"#
        )
    };
    for owner in ["land", "fix"] {
        let out = worked(&parked(owner, r#","awaiting":"o/r#42""#), "claude");
        has(&out, &["left o/r#42 to its checks or its merge queue and ended (agent-queue handoff --await): read /p/l.md first"]);
        // NEGATIVE CONTROL: a plain handoff's stale note is no lander's plan
        let out = worked(&parked(owner, ""), "claude");
        lacks(&out, &["/p/l.md"]);
    }
}
