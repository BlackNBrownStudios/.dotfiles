use super::*;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// An answered ask to merge o/r#7, its PR at A, the human's `said` given at second `at` of the minute.
fn ask(said: &str, at: u32) -> String {
    format!("id: k{at}\nkind: approval\nstatus: answered\nquestion: Merge o/r#7?\noptions: approve|merge|land|hold\nmerges: o/r#7@{A}:main\nanswer: {said}\nanswered_by: human\nanswered_at: 2027-01-02T00:00:{at:02}Z\n")
}

fn of(asks: &[String], ledger: &str) -> Option<String> {
    let asks: Vec<Ask> = asks.iter().map(|a| Ask::parse(a)).collect();
    // The plan session s approved in call c names o/r#7.
    let plan = |s: &str, c: &str| (s == "s" && c == "c").then(|| "merges: o/r#7\n".to_string());
    newest(&asks, ledger, &plan, "o/r#7").map(|y| format!("{} {}", y.by, &y.head[..1]))
}

fn epoch(at: u32) -> i64 {
    clock::stamp_epoch(&format!("2027-01-02T00:00:{at:02}Z")).unwrap()
}

fn line(plan: &str, at: u32, merges: &str) -> String {
    format!(
        "{{\"epoch\":{},\"plan\":\"/p/{plan}\",\"session\":\"s\",\"call\":\"c\",\"merges\":[{merges}]}}\n",
        epoch(at)
    )
}

fn is(s: &str) -> Option<String> {
    Some(s.to_string())
}

#[test]
fn a_yes_to_an_ask_to_merge_the_pr_stands_at_the_head_it_was_asked_at() {
    for said in [
        "approve",
        "Approved.",
        "merge",
        "land",
        "in session: Merge!",
    ] {
        assert_eq!(of(&[ask(said, 5)], ""), is("ask k5 a"), "{said}");
    }
    // NEGATIVE CONTROLS: every other answer, answerer and ask
    for said in ["hold", "do not merge", "yes", "merge, but watch CI", ""] {
        assert_eq!(of(&[ask(said, 5)], ""), None, "{said}");
    }
    let odd = |from: &str, to: &str| of(&[ask("merge", 5).replace(from, to)], "");
    assert_eq!(odd("by: human", "by: judge"), None);
    assert_eq!(odd("by: human", "by: agent"), None);
    assert_eq!(odd("by: human", "by:"), None);
    assert_eq!(odd("status: answered", "status: pending"), None);
    assert_eq!(odd("o/r#7@", "o/r#70@"), None);
    assert_eq!(odd("|merge|", "|"), None, "not one of its options");
    assert_eq!(odd(A, "aaaaaaa"), None, "a short sha");
    assert_eq!(odd(A, "--output=x"), None);
    assert_eq!(
        odd(&format!("@{A}:main"), ""),
        None,
        "the head did not read"
    );
    assert_eq!(odd(":main", ""), None, "no base");
    assert_eq!(odd("Merge o/r#7?", "Close o/r#7?"), None, "reworded");
    assert_eq!(odd("Merge o/r#7?", "Merge x/y#7?"), None, "another repo's");
    let note = |means: &str| odd("merges:", &format!("option_notes: a|{means}|c|d\nmerges:"));
    assert_eq!(note("it lands now"), is("ask k5 a"));
    assert_eq!(note("it lands once the rollback is in"), None);
    assert_eq!(odd("2027-01-02T00:00:05Z", ""), None);
}

#[test]
fn a_later_no_on_the_pr_voids_a_yes_and_a_later_yes_stands() {
    let yes = ask("merge", 5);
    assert_eq!(of(&[yes.clone(), ask("hold", 4)], ""), is("ask k5 a"));
    assert_eq!(of(&[yes.clone(), ask("hold", 5)], ""), None);
    assert_eq!(of(&[yes.clone(), ask("hold", 6)], ""), None);
    // a no to any question about the PR: one that records it, one that names it, the gate's own ask
    let no = "id: n\nkind: question\nstatus: answered\nanswered_by: human\nanswered_at: 2027-01-02T00:00:09Z\n";
    for about in [
        "answer: rework\nabout_pr: o/r#7\nquestion: Rework phase 3, or merge PR #7?",
        "answer: approve\nquestion: Close (o/r#7)?",
        "answer: neither\nquestion: Merge #7 or #8?",
        "answer: neither\nrepo: o/r\nquestion: Merge #7 or #8?",
        "answer: no\nquestion: Is git.example.com/o/r#7 good?",
        "answer: no\nquestion: Keep r#7's parser?",
    ] {
        assert_eq!(
            of(&[yes.clone(), format!("{no}{about}\n")], ""),
            None,
            "{about}"
        );
    }
    let gate = "id: g\nkind: approval\nstatus: answered\nanswered_by: human\nanswered_at: 2027-01-02T00:00:09Z\nquestion: q\ncontext: x (change 0123456789ab of o/r#7)\n";
    assert_eq!(
        of(&[yes.clone(), format!("{gate}answer: hold\n")], ""),
        None
    );
    assert_eq!(
        of(&[yes.clone(), format!("{gate}answer: approve\n")], ""),
        is("ask k5 a")
    );
    // a no to a question about another PR says nothing of this one
    let other = format!("{no}answer: no\nabout_pr: o/r#8\nquestion: Close o/r#8?\n");
    assert_eq!(of(&[yes.clone(), other], ""), is("ask k5 a"));
    let other = format!("{no}answer: no\nrepo: x/y\nquestion: Close #7 or x/r2#7?\n");
    assert_eq!(of(&[yes.clone(), other], ""), is("ask k5 a"));
    // the human dropping a later ask to merge it is a no, a sweep's drop is not
    let dropped = ask("", 9).replace("status: answered", "status: cancelled")
        + "closed_at: 2027-01-02T00:00:09Z\n";
    assert_eq!(of(&[yes.clone(), dropped.clone()], ""), is("ask k5 a"));
    assert_eq!(of(&[yes.clone(), dropped + "closed_by: human\n"], ""), None);
    // the human over a judge's answer, newer than the judge's stamp
    let over = ask("merge", 3).replace("by: human", "by: judge")
        + "human_answer: hold\ndelivery_at: 2027-01-02T00:00:08Z\n";
    assert_eq!(of(&[yes, over], ""), None);
}

#[test]
fn an_approved_plan_that_names_the_pr_is_a_yes_until_it_is_approved_without_it() {
    let seven = format!("\"x/y#1@{A}:main\",\"O/r#7@{B}:main\"");
    let named = line("p.md", 5, &seven);
    assert_eq!(of(&[], &named), is("plan p.md b"));
    assert_eq!(of(&[ask("hold", 6)], &named), None);
    assert_eq!(of(&[ask("hold", 4)], &named), is("plan p.md b"));
    assert_eq!(of(&[], &(line("p.md", 9, "") + &named)), None);
    assert_eq!(of(&[], &(line("q.md", 9, "") + &named)), is("plan p.md b"));
    // an epic's verdict on the plan writes a line with no merges, which says nothing of the PR
    let verdict = format!("{{\"epoch\":{},\"plan\":\"/p/p.md\"}}\n", epoch(9));
    assert_eq!(of(&[], &(named.clone() + &verdict)), is("plan p.md b"));
    // a line that does not read may be the plan approved again without the PR
    assert_eq!(of(&[], &(named.clone() + "{\"epoch\":9\n")), None);
    assert_eq!(
        of(&[], &("{\"epoch\":4\n".to_string() + &named)),
        is("plan p.md b")
    );
    // a line no session's record backs: another call, another session, a PR the approved plan does not name
    assert_eq!(of(&[], &named.replace("\"c\"", "\"d\"")), None);
    assert_eq!(of(&[], &named.replace("\"s\"", "\"t\"")), None);
    let none = |_: &str, _: &str| Some("merges: none\n".to_string());
    assert_eq!(newest(&[], &named, &none, "o/r#7"), None);
    // NEGATIVE CONTROLS: no head, another PR, a broken line
    assert_eq!(of(&[], &line("p.md", 5, "\"o/r#7\"")), None);
    assert_eq!(
        of(&[], &line("p.md", 5, &format!("\"o/r#70@{B}:main\""))),
        None
    );
    assert_eq!(of(&[], "{\"epoch\":5,\"plan\":"), None);
}

#[test]
fn only_a_bare_merge_question_asks_for_the_merge() {
    for q in [
        "Merge o/r#7?",
        "land the PR o/r#7",
        "Merge PR o/r#7 (CI: fix the parser)?",
    ] {
        assert_eq!(merge_asked(q), Some("o/r#7"), "{q}");
    }
    assert_eq!(
        merge_asked("Merge BlackNBrownStudios/.dotfiles#8398?"),
        Some("BlackNBrownStudios/.dotfiles#8398")
    );
    for q in [
        "Merge #7?",
        "Merge r#7?",
        "Merge?",
        "Merge the fix, o/r#7?",
        "Merge o/r#7 as soon as the rollback lands?",
        "Merge o/r#7, pending the security review?",
        "Merge o/r#7 (pending the security review)?",
        "Merge o/r#7 (without the migration)?",
        "Merge o/r#7 and o/r#8?",
        "Merge o/r#7 (replaces #6)?",
        "Merge https://x.y/o/r/pull/7?",
        "Close o/r#7?",
        "Should I merge o/r#7?",
    ] {
        assert_eq!(merge_asked(q), None, "{q}");
    }
}

#[test]
fn a_plan_is_approved_only_by_its_own_calls_result() {
    let used = |name: &str| {
        format!("{{\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"c1\",\"name\":\"{name}\"}}]}}}}\n")
    };
    let result = |id: &str, is_error: bool, extra: &str| {
        format!("{{\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"is_error\":{is_error}}}]}},\"toolUseResult\":{{\"plan\":\"P\"{extra}}}}}\n")
    };
    let (exit, yes) = (used("ExitPlanMode"), result("c1", false, ""));
    assert_eq!(approved_plan(&(exit.clone() + &yes), "c1"), is("P"));
    // NEGATIVE CONTROLS: no answer yet, a refusal, a subagent's plan, another call, another tool, no call
    for (text, call) in [
        (exit.clone(), "c1"),
        (exit.clone() + &result("c1", true, ""), "c1"),
        (
            exit.clone() + &result("c1", false, ",\"isAgent\":true"),
            "c1",
        ),
        (exit.clone() + &result("c2", false, ""), "c1"),
        (used("Bash") + &yes, "c1"),
        (yes.clone(), "c1"),
        (exit + &yes, ""),
    ] {
        assert_eq!(approved_plan(&text, call), None, "{text}");
    }
}
