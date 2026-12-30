//! fleet-bench prs: a PR's rollup as the watches read it, each check by its newest run, and the
//! Landing lane. A repo whose gate serializes landings posts a commit status
//! "Landing lane", pending with "waiting for lane, #N holds it" on each PR queued behind PR N. A PR
//! whose only pending check is that status waits on its holder, which is classed on its own row: it is
//! not CI that never started (ucp#4017 read so while #4012 held the lane, ar-10620).

use super::prs::{canon_ref, repo_name, PrsIn};
use super::review::{epoch, number};
use super::vals::n;
use fleet_base::json::Value;

const LANE: &str = "Landing lane";

/// The PR number a rollup pending only on the Landing lane names as its holder. None when any other
/// check is pending, the status is not pending or names no holder, or the read saw only part of the
/// contexts (a PR with over 100 of them is never read as a lane wait).
fn holder(p: &Value) -> Option<u64> {
    let cx = p.at("contexts");
    if p.at("checks").as_str() != Some("PENDING")
        || cx.at("totalCount").as_f64()? > cx.at("nodes").items().len() as f64
    {
        return None;
    }
    let mut pending = cx.at("nodes").items().iter().filter(|c| {
        match (c.at("context").as_str(), c.at("name").as_str()) {
            (Some(_), _) => matches!(c.at("state").as_str(), Some("PENDING" | "EXPECTED")),
            (_, Some(_)) => c.at("status").as_str() != Some("COMPLETED"),
            _ => false,
        }
    });
    let lane = pending.next()?;
    let text = fleet_base::json::field(lane, "description");
    let n = text
        .split_once("waiting for lane, #")?
        .1
        .split(' ')
        .next()?;
    (lane.at("context").as_str() == Some(LANE) && pending.next().is_none())
        .then(|| n.parse().ok())?
}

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

/// True when `o` is a row the watches read: not a draft or past the window (aged), not off, not a
/// Forgejo mirror, and not itself waiting on the lane (two waiters naming each other hold nothing).
fn read_by_watches(o: &Value, t: i64, b: &Value, r: &PrsIn) -> Result<bool, String> {
    let oref = o.at("ref").as_str().unwrap_or("");
    Ok(holder(o).is_none()
        && !o.at("draft").truthy()
        && (t - epoch(o.at("created"))?) as f64 <= number(b.at("window_d"))? * 86_400.0
        && canon_ref(oref, &r.forgejo) == oref
        && !repo_name(o)?.is_some_and(|n| r.off.iter().any(|x| x == n)))
}

/// `p` with its rollup read (`p` is any open PR of `r`, as prs_search shapes it): each check counts by
/// its newest run (`newest`), and a PR pending only on the Landing lane, its holder another open PR of its
/// repo that the watches read, gets checks LANE and `lane_holder`; any other PR keeps its checks (a
/// holder that is closed, a draft, aged, off or a mirror left a stale status, and that PR is stuck as
/// before). The raw `contexts` are dropped.
pub fn settle(p: &Value, t: i64, b: &Value, r: &PrsIn) -> Result<Value, String> {
    let mut p = p.clone();
    if let Some(state) = newest(&p) {
        p.put("checks", Value::Str(state.into()));
    }
    let me = p.at("ref").as_str().unwrap_or("").to_ascii_lowercase();
    if let (Some(num), Some((repo, _))) = (holder(&p), me.split_once('#')) {
        let want = format!("{repo}#{num}");
        let open = r.prs.iter().find(|o| {
            o.at("ref")
                .as_str()
                .is_some_and(|x| x.to_ascii_lowercase() == want)
        });
        if want != me && open.map_or(Ok(false), |o| read_by_watches(o, t, b, r))? {
            p.put("checks", Value::Str("LANE".into()));
            p.put("lane_holder", n(num as f64));
        }
    }
    if let Value::Obj(kv) = &mut p {
        kv.retain(|(k, _)| k != "contexts");
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    const AT: i64 = 1_796_688_000;

    /// One open PR as prs_search shapes it, idle 5h: `waits` is the Landing lane's holder, None for
    /// real CI still running; `draft` makes the row one no watch reads.
    fn pr(num: u32, waits: Option<u32>, draft: bool) -> String {
        let ctx = match waits {
            Some(h) => format!(
                r#"{{"context":"Landing lane","state":"PENDING","description":"waiting for lane, #{h} holds it"}}"#
            ),
            None => r#"{"name":"Checks (harness)","status":"IN_PROGRESS"}"#.to_owned(),
        };
        format!(
            r#"{{"ref":"o/u#{num}","branch":"x","draft":{draft},"created":"2026-12-06T00:00:00Z","updated":"2026-12-07T00:00:00Z","commit":"2026-12-07T19:00:00Z","mergeable":"MERGEABLE","checks":"PENDING","contexts":{{"totalCount":1,"nodes":[{ctx}]}}}}"#
        )
    }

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

    fn want(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(r, c)| ((*r).into(), (*c).into())).collect()
    }

    #[test]
    fn a_pr_waiting_on_an_open_holder_is_not_blocked_and_the_holder_is() {
        let rows = [pr(4017, Some(4012), false), pr(4012, None, false)];
        assert_eq!(
            classes(&rows),
            want(&[("o/u#4017", "none"), ("o/u#4012", "blocked")])
        );
    }

    #[test]
    fn a_holder_that_is_not_open_or_names_the_pr_itself_leaves_it_blocked() {
        let gone = [pr(4017, Some(4012), false)];
        assert_eq!(classes(&gone), want(&[("o/u#4017", "blocked")]));
        let itself = [pr(4017, Some(4017), false)];
        assert_eq!(classes(&itself), want(&[("o/u#4017", "blocked")]));
    }

    #[test]
    fn a_holder_no_watch_reads_hides_nothing() {
        let draft = [pr(4017, Some(4012), false), pr(4012, None, true)];
        assert_eq!(
            classes(&draft),
            want(&[("o/u#4017", "blocked"), ("o/u#4012", "aged")])
        );
        let cycle = [pr(4017, Some(4012), false), pr(4012, Some(4017), false)];
        assert_eq!(
            classes(&cycle),
            want(&[("o/u#4017", "blocked"), ("o/u#4012", "blocked")])
        );
    }

    #[test]
    fn a_pr_with_other_pending_checks_or_unseen_contexts_is_no_lane_wait() {
        let mixed = pr(4017, Some(4012), false)
            .replace(r#"]}}"#, r#",{"name":"gate","status":"QUEUED"}]}}"#);
        let partial =
            pr(4017, Some(4012), false).replace(r#""totalCount":1"#, r#""totalCount":101"#);
        let holder = pr(4012, None, false);
        for waiter in [mixed, partial] {
            let got = classes(&[waiter, holder.clone()]);
            assert_eq!(got[0], ("o/u#4017".into(), "blocked".into()));
        }
    }

    #[test]
    fn the_raw_contexts_never_reach_the_class_output_and_a_wait_names_its_holder() {
        let r = PrsIn {
            prs: json::stream(&[pr(4017, Some(4012), false), pr(4012, None, false)].join("\n"))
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
        let waiter = &out.at("prs").items()[0];
        assert_eq!(waiter.at("checks").as_str(), Some("LANE"));
        assert_eq!(waiter.at("lane_holder").as_f64(), Some(4012.0));
        assert_eq!(*waiter.at("contexts"), Value::Null);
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
