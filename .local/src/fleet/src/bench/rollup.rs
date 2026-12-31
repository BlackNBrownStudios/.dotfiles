//! fleet-bench prs: a PR's rollup as the watches read it, each check by its newest run.

use fleet_base::json::Value;

/// The rollup state with each check read by its newest run, or None to keep GitHub's. GitHub's rollup
/// stays FAILURE when an older run of a workflow was cancelled by the newer one that passed: #6776 was
/// mergeable CLEAN and read "checks red" for 5h (ar-10910). A newer run of the same workflow on the
/// same event replaces an older check of its name, and every cancelled check of the older run: a
/// cancelled matrix job can keep its `${{ matrix.x }}` name or another shard count (`unit 3/20`), which
/// no job of the newer run shares. Runs of two events never replace each other. Only a red rollup
/// whose contexts were all read, and that holds a replaced check, is read again.
fn newest(p: &Value) -> Option<&'static str> {
    let cx = p.at("contexts");
    let all = cx.at("nodes").items();
    if !matches!(p.at("checks").as_str(), Some("FAILURE" | "ERROR"))
        || cx.at("totalCount").as_f64()? > all.len() as f64
    {
        return None;
    }
    // (run id, workflow id, event) of a workflow's check; None for a commit status or an app's check
    let run = |c: &Value| {
        let r = c.at("checkSuite").at("workflowRun");
        let flow = r.at("workflow").at("databaseId").as_f64()?;
        Some((r.at("databaseId").as_f64()?, flow, r.at("event").text()))
    };
    let replaced = |c: &Value| {
        let Some((id, flow, event)) = run(c) else {
            return false;
        };
        let cut = c.at("conclusion").as_str() == Some("CANCELLED");
        all.iter().any(|o| {
            (cut || o.at("name").as_str() == c.at("name").as_str())
                && run(o).is_some_and(|(i, f, e)| i > id && f == flow && e == event)
        })
    };
    let kept: Vec<&Value> = all.iter().filter(|c| !replaced(c)).collect();
    if kept.len() == all.len() {
        return None;
    }
    // a check run has a conclusion once completed, a commit status a state
    let state = |c: &Value| match c.at("context").as_str() {
        Some(_) => c.at("state").as_str().unwrap_or("").to_owned(),
        None => c.at("conclusion").as_str().unwrap_or("").to_owned(),
    };
    let any = |red: &[&str]| kept.iter().any(|c| red.contains(&state(c).as_str()));
    Some(
        if any(&[
            "FAILURE",
            "ERROR",
            "CANCELLED",
            "TIMED_OUT",
            "ACTION_REQUIRED",
            "STARTUP_FAILURE",
        ]) {
            "FAILURE"
        } else if any(&["", "PENDING", "EXPECTED"]) {
            "PENDING"
        } else {
            "SUCCESS"
        },
    )
}

/// `p` with its rollup read: each check counts by its newest run (`newest`). The raw `contexts` are
/// dropped.
pub fn settle(p: &Value) -> Value {
    let mut p = p.clone();
    if let Some(state) = newest(&p) {
        p.put("checks", Value::Str(state.into()));
    }
    if let Value::Obj(kv) = &mut p {
        kv.retain(|(k, _)| k != "contexts");
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::prs::PrsIn;
    use fleet_base::json;

    const AT: i64 = 1_796_688_000;

    /// The (ref, class) of each PR after the whole classing, from the rows given.
    fn classes(rows: &[String]) -> Vec<(String, String)> {
        let r = PrsIn {
            prs: json::stream(&rows.join("\n"))
                .map(|x| x.unwrap().0)
                .collect(),
            items: Vec::new(),
            branches: Vec::new(),
            lim: json::parse("{}").unwrap(),
            off: Vec::new(),
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        let out = super::super::prs::prs(AT, &r).unwrap();
        let class = |p: &Value| {
            (
                fleet_base::json::field(p, "ref").to_owned(),
                fleet_base::json::field(p, "class").to_owned(),
            )
        };
        out.at("prs").items().iter().map(class).collect()
    }

    #[test]
    fn the_raw_contexts_never_reach_the_class_output() {
        let r = PrsIn {
            prs: json::stream(&rolled(&[("guard", PR, 11, DONE, PASS)]))
                .map(|x| x.unwrap().0)
                .collect(),
            items: Vec::new(),
            branches: Vec::new(),
            lim: json::parse("{}").unwrap(),
            off: Vec::new(),
            forgejo: Vec::new(),
            mergeable: Vec::new(),
        };
        let out = super::super::prs::prs(AT, &r).unwrap();
        assert_eq!(*out.at("prs").items()[0].at("contexts"), Value::Null);
    }

    /// A PR nobody works, idle 5h, whose red rollup holds one passed check and `runs`, each (name,
    /// event, run id, status, conclusion as JSON) of one workflow.
    fn rolled(runs: &[(&str, &str, u64, &str, &str)]) -> String {
        let run = |flow: u64, (name, ev, id, st, c): (&str, &str, u64, &str, &str)| {
            format!(
                r#"{{"name":"{name}","status":"{st}","conclusion":{c},"checkSuite":{{"workflowRun":{{"databaseId":{id},"event":"{ev}","workflow":{{"databaseId":{flow}}}}}}}}}"#
            )
        };
        let mut nodes = vec![run(1, ("lint", "pull_request", 99, DONE, PASS))];
        nodes.extend(runs.iter().map(|r| run(2, *r)));
        format!(
            r#"{{"ref":"o/u#6776","branch":"x","draft":false,"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"FAILURE","contexts":{{"totalCount":{},"nodes":[{}]}}}}"#,
            nodes.len(),
            nodes.join(",")
        )
    }

    const DONE: &str = "COMPLETED";
    const PASS: &str = r#""SUCCESS""#;
    const FAIL: &str = r#""FAILURE""#;
    const CUT: &str = r#""CANCELLED""#;
    const PR: &str = "pull_request";

    fn state(row: &str) -> Option<&'static str> {
        newest(&json::parse(row).unwrap())
    }

    #[test]
    fn a_run_cancelled_by_a_newer_one_never_reads_red_ar10910() {
        let old = ("guard", PR, 10, DONE, CUT);
        let class = |runs: &[_]| classes(&[rolled(runs)])[0].1.clone();
        // the newer run passed: green, whatever order the read lists them in
        let pass = ("guard", PR, 11, DONE, PASS);
        assert_eq!(class(&[old, pass]), "none");
        assert_eq!(class(&[pass, old]), "none");
        // the newer run waits for a runner: pending, still blocked
        let wait = ("guard", PR, 11, "QUEUED", "null");
        assert_eq!(state(&rolled(&[old, wait])), Some("PENDING"));
        assert_eq!(class(&[old, wait]), "blocked");
        // .dotfiles#6869's gate guard pair beside a check still queued: pending, not red (ar-11383)
        let pair = [
            ("gate guard", PR, 51049080115, DONE, CUT),
            ("gate guard", PR, 51049210448, DONE, PASS),
            ("tests", PR, 51049210448, "QUEUED", "null"),
        ];
        assert_eq!(state(&rolled(&pair)), Some("PENDING"));
        // a newer red, a lone cancel and a cancel after a pass stay red
        assert_eq!(class(&[old, ("guard", PR, 11, DONE, FAIL)]), "blocked");
        assert_eq!(class(&[old]), "blocked");
        assert_eq!(class(&[("guard", PR, 9, DONE, PASS), old]), "blocked");
        // contexts read in part keep GitHub's state
        let part = rolled(&[old, pass]).replace(r#""totalCount":3"#, r#""totalCount":101"#);
        assert_eq!(state(&part), None);
    }

    #[test]
    fn a_cancelled_matrix_job_is_replaced_whatever_its_name_but_a_failed_one_is_not() {
        let new = ("unit 1/22", PR, 11, DONE, PASS);
        for name in ["unit 1/20", "unit ${{ matrix.shard }}"] {
            let row = rolled(&[(name, PR, 10, DONE, CUT), new]);
            assert_eq!(state(&row), Some("SUCCESS"), "{name}");
        }
        assert_eq!(
            state(&rolled(&[("unit 1/20", PR, 10, DONE, FAIL), new])),
            None
        );
    }

    #[test]
    fn a_push_run_never_hides_a_red_pull_request_run() {
        let push = ("test", "push", 11, DONE, PASS);
        for c in [FAIL, CUT] {
            assert_eq!(state(&rolled(&[("test", PR, 10, DONE, c), push])), None);
        }
    }
}
