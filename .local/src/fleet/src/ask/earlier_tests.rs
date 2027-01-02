use super::*;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// An answered ask to merge o/r#7, its PR at A, the human's `said` given at second `at` of the minute.
fn ask(said: &str, at: u32) -> String {
    format!("id: k{at}\nkind: approval\nstatus: answered\nquestion: Merge o/r#7?\noptions: approve|merge|land|hold\nmerges: o/r#7@{A}\nanswer: {said}\nanswered_by: human\nanswered_at: 2027-01-02T00:00:{at:02}Z\n")
}

fn of(asks: &[String], ledger: &str) -> Option<String> {
    let asks: Vec<Ask> = asks.iter().map(|a| Ask::parse(a)).collect();
    newest(&asks, ledger, "o/r#7").map(|y| format!("{} {}", y.by, &y.head[..1]))
}

fn epoch(at: u32) -> i64 {
    clock::stamp_epoch(&format!("2027-01-02T00:00:{at:02}Z")).unwrap()
}

fn line(plan: &str, at: u32, merges: &str) -> String {
    format!(
        "{{\"epoch\":{},\"plan\":\"/p/{plan}\",\"merges\":[{merges}]}}\n",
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
    assert_eq!(odd(&format!("@{A}"), ""), None, "the head did not read");
    assert_eq!(odd("Merge o/r#7?", "Close o/r#7?"), None, "reworded");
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
    // the human over a judge's answer, newer than the judge's stamp
    let over = ask("merge", 3).replace("by: human", "by: judge")
        + "human_answer: hold\ndelivery_at: 2027-01-02T00:00:08Z\n";
    assert_eq!(of(&[yes, over], ""), None);
}

#[test]
fn an_approved_plan_that_names_the_pr_is_a_yes_until_it_is_approved_without_it() {
    let seven = format!("\"x/y#1@{A}\",\"O/r#7@{B}\"");
    let named = line("p.md", 5, &seven);
    assert_eq!(of(&[], &named), is("plan p.md b"));
    assert_eq!(of(&[ask("hold", 6)], &named), None);
    assert_eq!(of(&[ask("hold", 4)], &named), is("plan p.md b"));
    assert_eq!(of(&[], &(line("p.md", 9, "") + &named)), None);
    assert_eq!(of(&[], &(line("q.md", 9, "") + &named)), is("plan p.md b"));
    // an epic's verdict on the plan writes a line with no merges, which says nothing of the PR
    let verdict = format!("{{\"epoch\":{},\"plan\":\"/p/p.md\"}}\n", epoch(9));
    assert_eq!(of(&[], &(named + &verdict)), is("plan p.md b"));
    // NEGATIVE CONTROLS: no head, another PR, a broken line
    assert_eq!(of(&[], &line("p.md", 5, "\"o/r#7\"")), None);
    assert_eq!(of(&[], &line("p.md", 5, &format!("\"o/r#70@{B}\""))), None);
    assert_eq!(of(&[], "{\"epoch\":5,\"plan\":"), None);
}
