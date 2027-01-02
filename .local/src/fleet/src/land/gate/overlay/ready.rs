//! A public head and the item's private PR that each need the other (a fact checked both ways) land back to back, the
//! public one first, so the public one lands only while the private one can follow at once: its protected files have
//! the human's yes, its head holds private main and its own checks are green. Why: public #7484 merged on the both-ways
//! pass while its private half, dotfiles-private#801, waited on the human's yes to factory.json, so private main stayed
//! red and every private push waited behind it (2026-12-29, ar-12342). The protected-file op and its consent store are
//! called, not copied.
//!
//! A private PR the suites read as green at the public base, whose own checks are red, cannot land first either: those
//! checks build against public main, which lacks the head, when its need is one no suite reads (a new `agent-core`
//! verb). The gate cannot tell that red from a fault of its own, so the human's yes to landing the public head first,
//! asked through the same consent store, stands for the proof. Why: public #7570 and dotfiles-private#828 (ar-11707)
//! each needed the other, the gate said private first, #828 stayed red on public main, and only a hand enqueue past
//! forge-guard landed them (2026-12-31, ar-12969).

use super::{die, fail, git, Gate, Trees};
use crate::ask::consent::{self, Change, Question};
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

/// Why the human's yes is asked for a public head that lands before its private half.
const PAIR_WHY: &str = "The overlay gate would land the private PR first, but its own checks are red, most likely because they build against public main, which lacks the public PR. With your yes the public PR lands first and the private PR right after; private main is red until it does.";

/// A private PR `OWNER/REPO#N` as its flags name it, on the private checkout's origin forge.
struct Them {
    n: String,
    of: String,
    fj: String,
    ppr: String,
}

impl Them {
    fn new(t: &Trees, ppr: &str) -> Them {
        let (of, n) = ppr.rsplit_once('#').unwrap_or((ppr, ""));
        let host = origin_url(&t.conf.private).map_or_else(String::new, |u| url_host(&u));
        Them {
            n: n.to_string(),
            of: of.to_string(),
            fj: format!("{host}/{of}"),
            ppr: ppr.to_string(),
        }
    }

    fn flags(&self) -> [&str; 4] {
        [&self.n, &self.of, &self.fj, &self.ppr].map(String::as_str)
    }
}

/// Whether PPR (`OWNER/REPO#N`, on the private checkout's origin forge), whose own head is HEAD, can land now on private
/// MAIN. PR is the public PR, for the refusal.
pub(super) fn ready(t: &Trees, pr: &str, ppr: &str, (head, main): (&str, &str)) -> Gate {
    let them = Them::new(t, ppr);
    let them = them.flags();
    let why = match held(t, them, head, main)? {
        Some(why) => why,
        None => match checks(t, them, head, true)? {
            Ok(()) => return Ok(()),
            Err(not) => not.said(),
        },
    };
    // gate: al-overlay-gate
    die(format!("overlay: #{pr} and {ppr} each need the other (a fact checked both ways), so #{pr} lands only when {ppr} can land right after it, and it cannot now: {why}; once it can, re-run this landing"))
}

/// The checks of PPR, which the gate would land first, that are red on its own head HEAD, so it cannot land first: every
/// check counts, the queue doc one too, since its landing waits on all. None when they are green, still running or
/// unread, so the land-first advice stands.
pub(super) fn stuck(t: &Trees, ppr: &str, head: &str) -> Gate<Option<Vec<String>>> {
    let them = Them::new(t, ppr);
    Ok(match checks(t, them.flags(), head, false)? {
        Err(Unready::Red(reds)) => Some(reds),
        _ => None,
    })
}

/// The human's yes to the public PR landing before PPR, whose head is HEAD and whose checks REDS are red (named in the
/// refusal, not the ask, so a yes outlives a change in which checks are red): the line naming their yes, else the refusal. PPR must still be able to land right after (`held`), and the yes covers
/// the public head and HEAD alone, so a new push of either asks again.
pub(super) fn agreed(
    t: &Trees,
    ppr: &str,
    (head, main): (&str, &str),
    reds: &[String],
) -> Gate<String> {
    let c = t.c;
    let pr = &c.pr;
    let them = Them::new(t, ppr);
    if let Some(why) = held(t, them.flags(), head, main)? {
        // gate: al-overlay-gate
        return die(format!("overlay: #{pr} lands before {ppr} only when {ppr} can land right after it, and it cannot now: {why}; once it can, re-run this landing"));
    }
    let of = if c.pr_ref.is_empty() {
        format!("#{pr}")
    } else {
        c.pr_ref.clone()
    };
    let project = c.of("project");
    let what = format!("#{pr} lands before {ppr}, whose own checks are red");
    let question = format!("Land dotfiles #{pr} before {ppr}, whose own checks are red?");
    // The heads alone, never the red list: a re-run that reads other reds on the same heads keeps the human's yes.
    let shown = format!("Public head {}, private head {}", cut(&c.head), cut(head));
    let diff = consent::heads(&c.head, head);
    let r = c.pair_gate(&Change {
        what: &what,
        of: &of,
        question: Question::Says(&question),
        item: &c.item,
        project: &project,
        why: PAIR_WHY,
        shown: &shown,
        diff: &diff,
        // Not the public head: dispatch would land it on the yes with no session, and none would land PPR right after.
        head: "",
    });
    // The ask card the op relays from agent-ask in an attended pane: a landing run by hand shows it.
    eprint!("{}", r.err);
    let said = lastline(r.out.trim_end_matches('\n')).to_string();
    match r.rc {
        0 => Ok(said),
        // gate: al-overlay-gate
        HUMANS_TURN => die(format!("overlay: #{pr} and {ppr} each need the other: the gate would land {ppr} first, but its own checks are red ({}), so #{pr} lands first only on the human's yes: {said}", reds.join(", "))),
        // gate: none
        _ => fail("overlay", format!("asking the human whether #{pr} lands before {ppr}: {}", last(&r))),
    }
}

/// Why THEM cannot land on MAIN right after the public head, whatever its checks say: its protected files wait on the
/// human, or HEAD does not hold MAIN. None when neither does.
// gate: none
fn held(t: &Trees, them: [&str; 4], head: &str, main: &str) -> Gate<Option<String>> {
    Ok(protected(t, them, head, main)?.or_else(|| behind(t, head, main)))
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
        of: them,
        token: &c.token,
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
    let r = c.protected_gate(&ask, &env);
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

/// Whether THEM's checks on HEAD are green, the queue doc ones excused when EXCUSE; a read that fails is the refusal.
// gate: none
fn checks(t: &Trees, them: [&str; 4], head: &str, excuse: bool) -> Gate<Result<(), Unready>> {
    let r = t.c.head_checks_of(them, head);
    if r.rc != 0 {
        return Ok(Err(Unready::Not(format!(
            "its checks could not be read: {}",
            last(&r)
        ))));
    }
    let doc = if excuse {
        git(&[
            "-C",
            &t.path("priv"),
            "show",
            &format!("{head}:{QUEUE_DOC}"),
        ])
        .unwrap_or_default()
    } else {
        String::new()
    };
    Ok(unready(&r.out, workflow(&doc)))
}

/// Why a PR's checks are not green.
#[derive(Debug, PartialEq)]
enum Unready {
    /// The names of the red ones.
    Red(Vec<String>),
    /// None is red, and they are not all green: why.
    Not(String),
}

impl Unready {
    fn said(&self) -> String {
        match self {
            Unready::Red(reds) => format!("its checks are red: {}", reds.join(", ")),
            Unready::Not(why) => why.clone(),
        }
    }
}

/// The `name:` a workflow's TEXT gives, its checks' prefix on Forgejo.
fn workflow(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|l| l.strip_prefix("name:"))
        .map(|n| n.trim().trim_matches(['"', '\'']))
        .filter(|n| !n.is_empty())
}

/// STATUSES (`head_checks`' array) all green but those of the workflow named EXCUSED, else why not.
fn unready(statuses: &str, excused: Option<&str>) -> Result<(), Unready> {
    let not = |why: &str| Unready::Not(why.to_string());
    let all = json::parse(statuses).ok_or_else(|| not("its checks do not read as JSON"))?;
    let excused = excused.map(|n| format!("{n} / "));
    let kept: Vec<Value> = all
        .items()
        .iter()
        .filter(|c| {
            !excused
                .as_ref()
                .is_some_and(|p| c.str_at("name").starts_with(p.as_str()))
        })
        .cloned()
        .collect();
    let rollup = Value::obj(vec![("statusCheckRollup", Value::Arr(kept))]);
    let set = Settings::from_env();
    let checks = Checks::read(&rollup, &set)
        .map_err(|e| Unready::Not(format!("its checks do not read: {e}")))?;
    let reds: Vec<String> = checks
        .red_list()
        .items()
        .iter()
        .map(|c| c.str_at("name").to_string())
        .collect();
    if !reds.is_empty() {
        return Err(Unready::Red(reds));
    }
    match checks.ci() {
        "PASS" => Ok(()),
        "PENDING" => Err(not("its checks are still running")),
        _ => Err(not("no check has reported on its head")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Err(Unready::Red(vec![
                "queue doc / queue doc (pull_request)".into()
            ]))
        );
    }

    #[test]
    fn a_red_check_of_its_own_is_named_and_a_running_one_waits() {
        let red = of(&[
            status("tests / uncovered (pull_request)", "FAILURE", 2),
            status("layout / layout (pull_request)", "PENDING", 3),
        ]);
        assert_eq!(
            unready(&red, Some("queue doc")).map_err(|u| u.said()),
            Err("its checks are red: tests / uncovered (pull_request)".into())
        );
        let running = of(&[status("layout / layout (pull_request)", "PENDING", 3)]);
        assert_eq!(
            unready(&running, Some("queue doc")),
            Err(Unready::Not("its checks are still running".into()))
        );
        assert_eq!(
            unready("[]", Some("queue doc")),
            Err(Unready::Not("no check has reported on its head".into()))
        );
    }

    #[test]
    fn a_workflow_is_named_by_its_name_line() {
        assert_eq!(workflow("name: queue doc\n\non:\n"), Some("queue doc"));
        assert_eq!(workflow("name: \"queue doc\"\n"), Some("queue doc"));
        assert_eq!(workflow("on:\n"), None);
    }
}
