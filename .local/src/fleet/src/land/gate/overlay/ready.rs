//! A public head and the item's private PR that each need the other (a fact checked both ways) land back to back, the
//! public one first, so the public one lands only while the private one can follow at once: its protected files have
//! the human's yes, its head holds private main and its own checks are green. Why: public #7484 merged on the both-ways
//! pass while its private half, dotfiles-private#801, waited on the human's yes to factory.json, so private main stayed
//! red and every private push waited behind it (2026-12-29, ar-12342). The protected-file op and its consent store are
//! called, not copied.

use super::{die, fail, git, Gate, Trees};
use crate::land::gate::ctx::{cut, git_ok, last};
use crate::land::gate::validate::{protected_list, HUMANS_TURN};
use crate::land::plumb::{lastline, origin_url};
use crate::land::protected::Ask;
use crate::pr_ci::{Checks, Settings};
use agent_core::forge::remote::url_host;
use fleet_base::json::{self, Value};

/// The private workflow that runs the public queue doc job. Its checks on the private PR read public main, which lacks
/// the head until it lands, so they are red by design; the gate's own run of those suites with the pair stands for them.
const QUEUE_DOC: &str = ".forgejo/workflows/queue-doc.yml";

/// The ref private main is placed at in the gate's private clone, so the protected-file op reads `overlay/main`.
const MAIN_REF: &str = "refs/remotes/overlay/main";

/// Whether PPR (`OWNER/REPO#N`, on the private checkout's origin forge), whose own head is HEAD, can land now on private
/// MAIN. PR is the public PR, for the refusal.
pub(super) fn ready(t: &Trees, pr: &str, ppr: &str, (head, main): (&str, &str)) -> Gate {
    let (of, n) = ppr.rsplit_once('#').unwrap_or((ppr, ""));
    let host = origin_url(&t.conf.private).map_or_else(String::new, |u| url_host(&u));
    let fj = format!("{host}/{of}");
    let them = [n, of, fj.as_str(), ppr];
    // Its base, then its checks, then the ask: the human is asked about its protected files only once it holds private
    // main and is green (ar-12944: private 869 was asked 50 minutes after its check went red).
    let why = match behind(t, head, main) {
        Some(why) => why,
        None => match checks(t, them, head)? {
            Some(why) => why,
            None => match protected(t, them, head, main)? {
                Some(why) => why,
                None => return Ok(()),
            },
        },
    };
    // gate: al-overlay-gate
    die(format!("overlay: #{pr} and {ppr} each need the other (a fact checked both ways), so #{pr} lands only when {ppr} can land right after it, and it cannot now: {why}; once it can, re-run this landing"))
}

/// Why THEM (its PR flags) cannot merge on its protected files, None when none changed or the human approved: the
/// protected-file op at HEAD in the gate's clone, against MAIN, the change its own landing reads and asks about.
// gate: none
fn protected(t: &Trees, them: [&str; 4], head: &str, main: &str) -> Gate<Option<String>> {
    let rows = t.path("priv");
    git(&["-C", &rows, "checkout", "-qf", "--detach", head])
        .and_then(|_| git(&["-C", &rows, "update-ref", MAIN_REF, main]))
        // gate: none
        .or_else(|e| {
            fail(
                "overlay",
                format!("placing {}'s head in the gate's clone: {e}", them[3]),
            )
        })?;
    let c = t.c;
    let (list, project) = (protected_list(c), c.of("project"));
    let ask = Ask {
        pr: them[0],
        pr_ref: them[3],
        base: "main",
        remote: "overlay",
        item: &c.item,
        project: &project,
        list: &list,
    };
    let git_dir = format!("{rows}/.git");
    let env = [
        ("GIT_DIR", git_dir.as_str()),
        ("GIT_WORK_TREE", rows.as_str()),
    ];
    let r = c.protected_gate(them, &ask, &env);
    let said = lastline(r.out.trim_end_matches('\n')).to_string();
    Ok(match r.rc {
        0 => None,
        HUMANS_TURN => Some(said),
        _ => Some(format!(
            "its protected files could not be checked: {}",
            last(&r)
        )),
    })
}

/// Why HEAD's checks cannot stand for a landing on MAIN, None when HEAD holds MAIN. Forgejo runs a PR's checks on its
/// head alone, not merged with its base, so green checks on a head behind main prove nothing about the tree that lands.
/// Why: public #7589 landed on #877's checks from seven hours before; merged with private main, #877 went red on five
/// checks and could not follow, so private main stayed red for three hours and every private PR with it (ar-13057).
// gate: none
fn behind(t: &Trees, head: &str, main: &str) -> Option<String> {
    let rows = t.path("priv");
    let holds = git_ok(&["-C", &rows, "merge-base", "--is-ancestor", main, head]);
    (!holds).then(|| format!("its head {} does not hold private main {}, so its checks do not show it lands on main; merge private main into it, push, and wait for its checks", cut(head), cut(main)))
}

/// Why THEM's checks on HEAD are not green, None when they are.
// gate: none
fn checks(t: &Trees, them: [&str; 4], head: &str) -> Gate<Option<String>> {
    let r = t.c.head_checks_of(them, head);
    if r.rc != 0 {
        return Ok(Some(format!("its checks could not be read: {}", last(&r))));
    }
    let doc = git(&[
        "-C",
        &t.path("priv"),
        "show",
        &format!("{head}:{QUEUE_DOC}"),
    ])
    .unwrap_or_default();
    Ok(unready(&r.out, workflow(&doc)).err())
}

/// The `name:` a workflow's TEXT gives, its checks' prefix on Forgejo.
fn workflow(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|l| l.strip_prefix("name:"))
        .map(|n| n.trim().trim_matches(['"', '\'']))
        .filter(|n| !n.is_empty())
}

/// The workflow whose checks a PR of the checkout DIR is not judged by, as its QUEUE_DOC names it there; None in a
/// checkout without one. Dispatch's reap reads a pending protected-file ask's PR by this rule too, so an ask the gate
/// posted is not withdrawn for a red it excuses (ar-12944).
pub(crate) fn excused_in(dir: &str) -> Option<String> {
    let text = std::fs::read_to_string(std::path::Path::new(dir).join(QUEUE_DOC)).ok()?;
    workflow(&text).map(str::to_string)
}

/// CHECKS without those of the workflow named EXCUSED.
pub(crate) fn excuse(checks: &[Value], excused: Option<&str>) -> Vec<Value> {
    let excused = excused.map(|n| format!("{n} / "));
    let kept = checks.iter().filter(|c| {
        !excused
            .as_ref()
            .is_some_and(|p| c.str_at("name").starts_with(p.as_str()))
    });
    kept.cloned().collect()
}

/// STATUSES (`head_checks`' array) all green but those of the workflow named EXCUSED, else why not.
fn unready(statuses: &str, excused: Option<&str>) -> Result<(), String> {
    let all = json::parse(statuses).ok_or_else(|| "its checks do not read as JSON".to_string())?;
    let kept = excuse(all.items(), excused);
    let rollup = Value::obj(vec![("statusCheckRollup", Value::Arr(kept))]);
    let set = Settings::from_env();
    let checks = Checks::read(&rollup, &set).map_err(|e| format!("its checks do not read: {e}"))?;
    let reds: Vec<String> = checks
        .red_list()
        .items()
        .iter()
        .map(|c| c.str_at("name").to_string())
        .collect();
    if !reds.is_empty() {
        return Err(format!("its checks are red: {}", reds.join(", ")));
    }
    match checks.ci() {
        "PASS" => Ok(()),
        "PENDING" => Err("its checks are still running".into()),
        _ => Err("no check has reported on its head".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkout_names_the_workflow_its_prs_are_not_judged_by_and_its_checks_go_without_it() {
        let s = fleet_base::test_util::Scratch::new("overlay-excused");
        let d = s.0.to_string_lossy().to_string();
        // NEGATIVE CONTROL: a checkout with no queue doc excuses nothing.
        assert_eq!(excused_in(&d), None);
        let doc = s.0.join(QUEUE_DOC);
        std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
        std::fs::write(&doc, "name: queue doc\non:\n  pull_request:\n").unwrap();
        assert_eq!(excused_in(&d).as_deref(), Some("queue doc"));
        let checks: Vec<Value> = [
            status("queue doc / queue-doc", "failure", 1),
            status("ci / test", "success", 2),
        ]
        .iter()
        .map(|c| json::parse(c).unwrap())
        .collect();
        let kept = excuse(&checks, Some("queue doc"));
        assert_eq!(
            kept.iter().map(|c| c.str_at("name")).collect::<Vec<_>>(),
            ["ci / test"]
        );
        assert_eq!(excuse(&checks, None).len(), 2);
    }

    fn status(name: &str, state: &str, run: u32) -> String {
        format!(
            r#"{{"state":"{state}","name":"{name}","context":"{name}","detailsUrl":"https://f/o/r/actions/runs/{run}/jobs/0"}}"#
        )
    }

    fn of(all: &[String]) -> String {
        format!("[{}]", all.join(","))
    }

    #[test]
    fn the_queue_doc_checks_red_by_design_are_excused_and_every_other_must_be_green() {
        let all = of(&[
            status("queue doc / queue doc (pull_request)", "FAILURE", 1),
            status("tests / uncovered (pull_request)", "SUCCESS", 2),
        ]);
        assert_eq!(unready(&all, Some("queue doc")), Ok(()));
        assert_eq!(
            unready(&all, None),
            Err("its checks are red: queue doc / queue doc (pull_request)".into())
        );
    }

    #[test]
    fn a_red_check_of_its_own_is_named_and_a_running_one_waits() {
        let red = of(&[
            status("tests / uncovered (pull_request)", "FAILURE", 2),
            status("layout / layout (pull_request)", "PENDING", 3),
        ]);
        assert_eq!(
            unready(&red, Some("queue doc")),
            Err("its checks are red: tests / uncovered (pull_request)".into())
        );
        let running = of(&[status("layout / layout (pull_request)", "PENDING", 3)]);
        assert_eq!(
            unready(&running, Some("queue doc")),
            Err("its checks are still running".into())
        );
        assert_eq!(
            unready("[]", Some("queue doc")),
            Err("no check has reported on its head".into())
        );
    }

    #[test]
    fn a_workflow_is_named_by_its_name_line() {
        assert_eq!(workflow("name: queue doc\n\non:\n"), Some("queue doc"));
        assert_eq!(workflow("name: \"queue doc\"\n"), Some("queue doc"));
        assert_eq!(workflow("on:\n"), None);
    }
}
