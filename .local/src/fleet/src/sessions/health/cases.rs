//! The `main_state` and `pr_stuck` cases tests/unit/fleet_sessions/fleet_sessions_ci.bats drove through
//! `fleet-sessions store main-state|pr-stuck`, each test named as its bats case was and each run
//! built as the bats `r`, `o`, `su` and `pr` helpers did (ar-11842).

use super::*;

const PARTIAL: &str = r"\((named|affected)\)$";
const STALE: f64 = 72.0; // mechanism: the test pins the window the bats suite read, MAIN_STALE_HOURS's default

/// `r <title> <conclusion> <sha> <minute> [path]`: a completed run, the path its title's first word.
fn r(title: &str, conclusion: &str, sha: &str, minute: u32) -> String {
    rp(title, conclusion, sha, minute, None)
}

fn rp(title: &str, conclusion: &str, sha: &str, minute: u32, path: Option<&str>) -> String {
    let path = path.map_or_else(
        || format!("{}.yml", title.split(' ').next().unwrap_or(title)),
        str::to_string,
    );
    format!(
        r#"{{"workflowName":"{title}","workflowPath":"{path}","status":"completed","conclusion":"{conclusion}","headSha":"{sha}","createdAt":"2026-10-25T10:{minute:02}:00Z"}}"#
    )
}

/// `su`: a red the ledger stamped setup_only.
fn su(title: &str, sha: &str, minute: u32) -> String {
    let red = r(title, "failure", sha, minute);
    format!("{},\"setupOnly\":true}}", &red[..red.len() - 1])
}

/// `o <name> <status> <sha> <minute>`: a run the ledger still holds open.
fn o(name: &str, status: &str, sha: &str, minute: u32) -> String {
    format!(
        r#"{{"workflowName":"{name}","workflowPath":"{name}.yml","status":"{status}","conclusion":null,"headSha":"{sha}","createdAt":"2026-10-25T10:{minute:02}:00Z"}}"#
    )
}

fn arr(rows: &[String]) -> String {
    format!("[{}]", rows.join(","))
}

fn at(minute: u32) -> i64 {
    clock::from_utc_iso(&format!("2026-10-25T10:{minute:02}:00Z")).unwrap()
}

/// main_state's lines, the newline off the end as bats' `run` leaves it.
fn ms(rows: &[String]) -> String {
    main_state(&arr(rows), PARTIAL, STALE)
        .unwrap()
        .trim_end()
        .to_string()
}

#[test]
fn main_state_names_each_workflow_whose_latest_decided_run_failed_with_its_last_green() {
    assert_eq!(
        ms(&[
            r("Tests", "success", "g1", 1),
            r("Tests", "failure", "r1", 2),
            r("Checks", "success", "c1", 3)
        ]),
        "Tests\tr1\tg1\t-"
    );
    // a red streak names its FIRST red, so the fact holds still while the streak runs on
    assert_eq!(
        ms(&[
            r("Tests", "success", "g1", 1),
            r("Tests", "failure", "r1", 2),
            r("Tests", "failure", "r2", 3)
        ]),
        "Tests\tr1\tg1\t-"
    );
    assert_eq!(
        ms(&[r("Cat", "failure", "r1", 1), r("Cat", "failure", "r2", 2)]),
        "Cat\tr1\t-\t-"
    );
    // a red followed by a green is healthy
    assert_eq!(
        ms(&[
            r("Tests", "failure", "r1", 1),
            r("Tests", "success", "g2", 2)
        ]),
        ""
    );
    // cancelled and running runs decide nothing; never green in the window reads -
    let running = r#"{"workflowName":"Multi","status":"in_progress","conclusion":"","headSha":"y","createdAt":"2026-10-25T10:09:00Z"}"#;
    assert_eq!(
        ms(&[
            r("Multi", "failure", "r1", 1),
            r("Multi", "cancelled", "x", 2),
            running.to_string()
        ]),
        "Multi\tr1\t-\t-"
    );
    assert_eq!(ms(&[]), "");
}

#[test]
fn main_state_passes_over_a_red_that_failed_only_in_setup_it_neither_starts_nor_ends_a_streak_ar_8046(
) {
    assert_eq!(
        ms(&[r("Tests", "success", "g1", 1), su("Tests", "s1", 2)]),
        ""
    );
    // it does not hide a real red before it, nor end the wait on an open run after a one-run red
    assert_eq!(
        ms(&[
            r("Tests", "success", "g1", 1),
            r("Tests", "failure", "r1", 2),
            su("Tests", "s1", 3)
        ]),
        "Tests\tr1\tg1\t-"
    );
    let queued = r#"{"workflowName":"Tests","workflowPath":"Tests.yml","status":"queued","conclusion":null,"headSha":"n1","createdAt":"2026-10-25T10:04:00Z"}"#;
    assert_eq!(
        ms(&[
            r("Tests", "failure", "r1", 2),
            su("Tests", "s1", 3),
            queued.to_string()
        ]),
        format!("Tests\tr1\t-\t{}", at(4))
    );
    // NEGATIVE CONTROL: the same red not stamped is a real red
    assert_eq!(
        ms(&[
            r("Tests", "success", "g1", 1),
            r("Tests", "failure", "s1", 2)
        ]),
        "Tests\ts1\tg1\t-"
    );
}

#[test]
fn main_state_names_the_start_of_a_later_run_still_open_after_a_one_run_red_and_nothing_after_a_second_red_ar_7198(
) {
    // a curl flake on one run, the next two running: the newest open run is named, so an older one
    // stuck queued does not end the wait early
    assert_eq!(
        ms(&[
            r("Image", "success", "g1", 1),
            r("Image", "failure", "r1", 2),
            o("Image", "in_progress", "n1", 4),
            o("Image", "queued", "n0", 3)
        ]),
        format!("Image\tr1\tg1\t{}", at(4))
    );
    // a cancelled run between them decides nothing
    assert_eq!(
        ms(&[
            r("Image", "failure", "r1", 2),
            r("Image", "cancelled", "x", 3),
            o("Image", "in_progress", "n1", 4)
        ]),
        format!("Image\tr1\t-\t{}", at(4))
    );
    // NEGATIVE CONTROLS: a second red is a real red, due at once
    assert_eq!(
        ms(&[
            r("Image", "success", "g1", 1),
            r("Image", "failure", "r1", 2),
            r("Image", "failure", "r2", 3),
            o("Image", "in_progress", "n1", 4)
        ]),
        "Image\tr1\tg1\t-"
    );
    // an open run older than the red, or another workflow's, says nothing about it
    assert_eq!(
        ms(&[
            o("Image", "in_progress", "n0", 1),
            r("Image", "failure", "r1", 2)
        ]),
        "Image\tr1\t-\t-"
    );
    assert_eq!(
        ms(&[
            r("Image", "failure", "r1", 2),
            o("Tests", "in_progress", "t1", 4)
        ]),
        "Image\tr1\t-\t-"
    );
}

#[test]
fn main_state_passes_over_a_workflow_with_no_run_in_main_stale_hours_before_the_branchs_newest_run_ar_1892(
) {
    // a parked workflow's last red, four days before the branch's newest run
    let old = r#"{"workflowName":"HD","workflowPath":"hd.yml","status":"completed","conclusion":"failure","headSha":"h1","createdAt":"2026-10-21T10:00:00Z"}"#.to_string();
    assert_eq!(ms(&[old.clone(), r("Tests", "success", "g1", 1)]), "");
    // a fresh red beside the stale one still reads red
    assert_eq!(
        ms(&[old.clone(), r("Tests", "failure", "t1", 1)]),
        "Tests\tt1\t-\t-"
    );
    // a quiet branch keeps its red: the window counts back from the newest run, not from now
    assert_eq!(ms(&[old.clone()]), "HD\th1\t-\t-");
    // a run with no createdAt keeps no workflow live, and with none dated every run passes
    let undated = r#"{"workflowName":"Multi","workflowPath":"multi.yml","status":"completed","conclusion":"failure","headSha":"m1","createdAt":null}"#.to_string();
    assert_eq!(
        ms(&[old.clone(), r("Tests", "success", "g1", 1), undated.clone()]),
        ""
    );
    assert_eq!(ms(&[undated]), "Multi\tm1\t-\t-");
    // NEGATIVE CONTROL: inside the window the same red reads red
    let wide = main_state(&arr(&[old, r("Tests", "success", "g1", 1)]), PARTIAL, 200.0).unwrap();
    assert_eq!(wide.trim_end(), "HD\th1\t-\t-");
}

#[test]
fn main_state_reads_a_workflow_by_its_file_so_a_run_title_that_moves_on_leaves_no_red_behind_ar_1048(
) {
    // NEGATIVE CONTROL: grouped by title, the old title stays red once the file's runs carry a new one
    assert_eq!(
        ms(&[
            r("Multi (nightly)", "failure", "r1", 1),
            r("Multi (all)", "success", "g1", 2)
        ]),
        ""
    );
    // a streak spanning two titles is one red, named by its first run, so the fact holds still
    assert_eq!(
        ms(&[
            r("Multi (all)", "success", "g1", 1),
            r("Multi (nightly)", "failure", "r1", 2),
            r("Multi (all)", "failure", "r2", 3)
        ]),
        "Multi (nightly)\tr1\tg1\t-"
    );
    // one title in two files is two workflows
    assert_eq!(
        ms(&[
            rp("Tests", "failure", "r1", 1, Some("a.yml")),
            rp("Tests", "success", "g1", 2, Some("b.yml"))
        ]),
        "Tests\tr1\t-\t-"
    );
}

#[test]
fn main_state_a_run_of_part_of_the_suite_neither_clears_nor_raises_a_red_ar_1048() {
    // NEGATIVE CONTROL: with the file as the only key, this hand run hides the nightly's red
    assert_eq!(
        ms(&[
            r("Multi (all)", "failure", "r1", 1),
            r("Multi (named)", "success", "g1", 2)
        ]),
        "Multi (all)\tr1\t-\t-"
    );
    assert_eq!(
        ms(&[
            r("Multi (all)", "success", "g1", 1),
            r("Multi (named)", "failure", "r1", 2),
            r("Tests (affected)", "failure", "r2", 3)
        ]),
        ""
    );
    let none = main_state(
        &arr(&[
            r("Multi (all)", "success", "g1", 1),
            r("Multi (named)", "failure", "r1", 2),
        ]),
        "^$",
        STALE,
    )
    .unwrap();
    assert_eq!(none.trim_end(), "Multi (named)\tr1\tg1\t-");
}

/// `pr <branch> <conclusion> <id> <minute> [event]`: a Gate guard run on a PR branch.
fn pr(branch: &str, conclusion: &str, id: u32, minute: u32, event: &str) -> String {
    let run = rp(
        "Gate guard",
        conclusion,
        &format!("s{id}"),
        minute,
        Some("guard.yml"),
    );
    format!(
        "{},\"headBranch\":\"{branch}\",\"id\":{id},\"event\":\"{event}\"}}",
        &run[..run.len() - 1]
    )
}

fn stuck(rows: &[String]) -> String {
    pr_stuck(&arr(rows), STALE).unwrap().trim_end().to_string()
}

#[test]
fn pr_stuck_names_a_pr_only_workflow_whose_newest_run_on_each_of_3_branches_failed_to_start_ar_9632(
) {
    let p = "pull_request_target";
    let three = || {
        vec![
            pr("feat/a", "startup_failure", 11, 1, p),
            pr("feat/b", "startup_failure", 12, 2, p),
            pr("feat/c", "startup_failure", 13, 3, p),
        ]
    };
    assert_eq!(stuck(&three()), "Gate guard\t13\t3");
    // a branch's later run that started clears it: that branch's newest run decides
    let mut cleared = three();
    cleared.push(pr("feat/a", "success", 14, 4, p));
    assert_eq!(stuck(&cleared), "");
    // so does a later run still queued or open: it started
    let open = pr("feat/a", "success", 14, 4, p)
        .replace(r#""status":"completed""#, r#""status":"in_progress""#)
        .replace(r#""conclusion":"success""#, r#""conclusion":"""#);
    let mut running = three();
    running.push(open);
    assert_eq!(stuck(&running), "");
    // two branches are under the bar
    assert_eq!(stuck(&three()[..2]), "");
    // more runs on one branch are one branch
    assert_eq!(
        stuck(&[
            pr("feat/a", "startup_failure", 11, 1, p),
            pr("feat/a", "startup_failure", 12, 2, p),
            pr("feat/a", "startup_failure", 13, 3, p)
        ]),
        ""
    );
    // a workflow that runs on the default branch too is main_state's, not this
    let mut on_main = three();
    on_main.push(pr("main", "startup_failure", 14, 4, "push"));
    assert_eq!(stuck(&on_main), "");
    // NEGATIVE CONTROL: a single failed PR run raises nothing
    assert_eq!(stuck(&three()[..1]), "");
}
