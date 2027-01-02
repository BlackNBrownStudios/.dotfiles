//! The landing reads of a session's open PR: the item that owns a PR (a land step or an item
//! whose `pr:` lists it), the wait an open PR reads (its chain, its validate verdict, GitHub's
//! merge queue, a base red another item owns) and whether a row's branch PR is this session's
//! work. The PR-store files they read are filled before it calls them (fills.rs).

use super::git::{self, Base};
use super::proof::{self, Claim, Head};
use super::prs;
use fleet_base::json::{self, Value};
use fleet_store::queue::owners::Item;
use std::path::Path;

/// Which item states may own a PR: any but done (a base red's owner), or a live one (queued,
/// running or review, `queue::store::ACTIVE`: a handed PR's).
#[derive(Clone, Copy, PartialEq)]
pub enum Keep {
    NotDone,
    Live,
}

/// The item fields that list a PR (owners.rs `owns_pr`), as `handed::pr_owner`'s `fields`
/// names them; an empty list counts only a land step.
pub const PR_FIELDS: &str = "pr open_pr";

/// What `open_pr_owner` looks for: `pr`, `<owner/repo>#<n>` lowercased; whether an item's `pr:`
/// and `open_pr:` list it (`fields` not empty) or only a land step owns it; the `own` item slugs
/// (comma list, `-` for none); this session's `sid` and `<server:tmux session>` `me` (empty for
/// none). A live owner may also be a land step of the PR.
pub struct Ask<'a> {
    pub pr: &'a str,
    pub keep: Keep,
    pub fields: &'a str,
    pub own: &'a str,
    pub sid: &'a str,
    pub me: &'a str,
}

/// One queue item owns the PR as `a` asks, by owners.rs's rule (`owns_pr`; this session's own
/// item, `of_session`, owns nothing for it unless queued); Err where jq's read of it would fail
/// (an item that is no object, a slug or `sessions:` that is no string), which ends the lookup
/// with no answer.
fn owns(item: &Value, a: &Ask) -> Result<bool, ()> {
    match item {
        Value::Null => return Ok(false),
        Value::Obj(_) => {}
        _ => return Err(()),
    }
    let state = json::truthy_text(item.at("state"));
    let kept = match a.keep {
        Keep::NotDone => state != "done",
        Keep::Live => fleet_store::queue::store::ACTIVE.contains(&state.as_str()),
    };
    if !kept {
        return Ok(false);
    }
    let slug = match item.at("slug") {
        Value::Str(s) => s.as_str(),
        Value::Null => "",
        _ => return Err(()),
    };
    if format!(",{},", a.own).contains(&format!(",{slug},")) {
        return Ok(false);
    }
    let it = Item::from_json(item);
    if item.at("state").as_str() != Some("queued") {
        if it.of_session(a.me, a.sid) {
            return Ok(false);
        }
        let sessions = item.at("sessions");
        let odd = sessions.truthy() && sessions.as_str().is_none();
        if odd && !a.sid.is_empty() && it.reads_sessions(a.me) {
            return Err(());
        }
    }
    Ok(it.owns_pr(a.pr, !a.fields.trim().is_empty(), a.keep == Keep::Live))
}

/// The slug of the first queue item in `q` (q_row lines) that owns the PR as `a` asks, else None.
/// A line jq could not read, or an item it would fail on, answers None, as the jq it replaced did.
pub fn open_pr_owner(q: &str, a: &Ask) -> Option<String> {
    for item in json::stream(q) {
        let (item, _) = item.ok()?;
        if owns(&item, a).ok()? {
            return item.at("slug").as_str().map(str::to_string);
        }
    }
    None
}

/// The item that is not done, is not one of the row's own (`own`), and lists PR `pr` of `dir`'s
/// repo in its `pr:` or `open_pr:`: its red is the base's until that item lands (ar-1513).
fn base_red_owner(q: &str, dir: &str, pr: &str, own: &str) -> Option<String> {
    let repo = git::origin_repo(dir);
    if pr.is_empty() || !pr.bytes().all(|b| b.is_ascii_digit()) || repo.is_empty() {
        return None;
    }
    let pr = format!("{}#{pr}", repo.to_lowercase());
    let ask = Ask {
        pr: &pr,
        keep: Keep::NotDone,
        fields: PR_FIELDS,
        own,
        sid: "",
        me: "",
    };
    open_pr_owner(q, &ask)
}

/// An open PR's facts as collect holds them: `g` (1 when the row has a git PR), its state, its
/// sibling repo (`-` for the clone's own), its clone (`-` for none), its CI, number and head, the
/// `after:` item its item waits on (empty for none), the row's item slugs (`-` for none) and the
/// files of the workflows red on its base (empty unless the base is RED).
pub struct OpenPr<'a> {
    pub g: &'a str,
    pub state: &'a str,
    pub xr: &'a str,
    pub gd: &'a str,
    pub ci: &'a str,
    pub pr: &'a str,
    pub oid: &'a str,
    pub chain: &'a str,
    pub islugs: &'a str,
    /// The pending ask its protected file waits on (ask/consent.rs waiting), or "-".
    pub consent: &'a str,
    pub base_reds: &'a [String],
}

/// The PR has a red workflow, and each one is red on its base.
fn red_as_base(key: &str, p: &OpenPr) -> bool {
    let reds = prs::red_workflows(key, p.pr);
    !reds.is_empty() && reds.iter().all(|wf| p.base_reds.contains(wf))
}

/// The wait the bucket reads (empty for none). A green or unknown-CI PR waits on its chain, else
/// carries its item's validate verdict (ar-5286), else waits on the answered ask its item is held on
/// (ar-12811), else on the human's yes to its protected file (ar-12226), else on GitHub's merge
/// queue (ar-9157). A
/// red PR that another item claims waits on that item (ar-1513) while every workflow red on it is red
/// on its base too: any other red is the PR's own to fix (ar-13022). `q` is the queue
/// lines, `key` the PR store.
pub fn pr_wait(q: &str, p: &OpenPr, key: &str, base: &Base, asks: &Path) -> String {
    if p.g != "1" || p.state != "OPEN" || p.xr != "-" {
        return String::new();
    }
    let mut w = String::new();
    if !matches!(p.ci, "FAIL" | "PENDING" | "NOSTART") {
        if !p.chain.is_empty() {
            w = format!("after: {}", p.chain);
        } else if !matches!(p.islugs, "" | "-") && !matches!(p.oid, "" | "-") {
            let head = Head {
                oid: p.oid,
                clone: p.gd,
                base,
            };
            w = proof::validate_hold(q, p.islugs, &head).unwrap_or_default();
        }
        if w.is_empty() {
            w = proof::ask_hold(q, p.islugs, asks).unwrap_or_default();
        }
        // After the agents' own holds, which stay theirs to clear: then only the human's yes lands it.
        if w.is_empty() && p.consent != "-" {
            w = format!("consent {}", p.consent);
        }
        if w.is_empty() && p.gd != "-" && prs::merge_queued(key, p.pr) {
            w = "GitHub's merge queue".into();
        }
    }
    if w.is_empty() && p.ci == "FAIL" && p.gd != "-" && red_as_base(key, p) {
        if let Some(h) = base_red_owner(q, p.gd, p.pr, p.islugs).filter(|h| !h.is_empty()) {
            w = format!("base red, owned by {h}");
        }
    }
    w
}

/// What of the row's branch PR is not this session's work, None when all of it is. `pr`, the whole
/// PR: a finished one (MERGED or CLOSED) on this machine (`host` `-`) with a transcript that another
/// session made (`pr_made_here` says no), or an open one whose validate item here recorded a fail
/// verdict (ar-5260): it is the author's to fix. `conflict`, its conflict with the base alone: an
/// open one a validate item here reviews (its `review_pr`), whose head it must not move (ar-10712).
pub fn pr_not_here(
    q: &str,
    host: &str,
    state: &str,
    islugs: &str,
    c: &Claim,
) -> Option<&'static str> {
    match state {
        "MERGED" | "CLOSED" => (host == "-"
            && std::fs::metadata(c.transcript).is_ok_and(|m| m.len() > 0)
            && !proof::pr_made_here(c))
        .then_some("pr"),
        "OPEN" if islugs == "-" => None,
        "OPEN" if proof::validate_failed_here(q, islugs) => Some("pr"),
        "OPEN" => proof::validate_reviews(q, islugs, c.n).then_some("conflict"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask<'a>(own: &'a str, sid: &'a str, me: &'a str) -> Ask<'a> {
        Ask {
            pr: "o/c#9",
            keep: Keep::Live,
            fields: "pr",
            own,
            sid,
            me,
        }
    }

    #[test]
    fn a_base_red_is_owned_by_an_item_not_done_and_not_the_rows_own() {
        let red = concat!(
            r#"{"slug":"d1","state":"done","pr":"o/c#9"}"#,
            "\n",
            r#"{"slug":"own1","state":"running","pr":"o/c#9"}"#,
            "\n",
            r#"{"slug":"num","state":5,"open_pr":"o/c#9"}"#,
            "\n",
            r#"{"slug":"bare","open_pr":"O/C#9"}"#,
            "\n",
        );
        let of = |q: &str, own: &str| {
            let a = Ask {
                pr: "o/c#9",
                keep: Keep::NotDone,
                fields: "pr open_pr",
                own,
                sid: "",
                me: "",
            };
            open_pr_owner(q, &a).unwrap_or_default()
        };
        assert_eq!(of(red, "-"), "own1");
        assert_eq!(
            of(red, "own1"),
            "num",
            "a state that is no string is not done"
        );
        assert_eq!(
            of(red, "own1,num"),
            "bare",
            "no state is not done, and refs are case-blind"
        );
        let no_bare: String = red
            .lines()
            .filter(|l| !l.contains("bare"))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(of(&no_bare, "own1,num"), "");
        assert_eq!(
            of(&format!("{{\n{red}"), "-"),
            "",
            "a line jq cannot read answers nothing"
        );
        assert_eq!(
            of(&format!("[1]\n{red}"), "-"),
            "",
            "an item jq fails on answers nothing"
        );
        assert_eq!(
            of(&format!("null\n{red}"), "-"),
            "own1",
            "a null line owns nothing"
        );
    }

    #[test]
    fn a_pr_is_not_owned_by_this_sessions_own_item_unless_it_is_queued() {
        let q = concat!(
            r#"{"slug":"mine","state":"running","pr":"o/c#9","session":"w:agent-1","sessions":"s2"}"#,
            "\n",
            r#"{"slug":"held","state":"review","pr":"o/c#9","sessions":"s1 s2"}"#,
            "\n",
            r#"{"slug":"next","state":"queued","pr":"o/c#9","session":"w:agent-1"}"#,
            "\n",
        );
        assert_eq!(open_pr_owner(q, &ask("-", "", "")).as_deref(), Some("mine"));
        assert_eq!(
            open_pr_owner(q, &ask("-", "s2", "w:agent-1")).as_deref(),
            Some("next")
        );
        assert_eq!(
            open_pr_owner(q, &ask("-", "s2", "box@w:agent-1")).as_deref(),
            Some("next"),
            "a worker's row is its bare session"
        );
        assert_eq!(
            open_pr_owner(q, &ask("-", "s9", "w:agent-2")).as_deref(),
            Some("mine")
        );
        let bad = r#"{"slug":"x","state":"running","pr":"o/c#9","sessions":["s2"]}"#;
        assert_eq!(
            open_pr_owner(bad, &ask("-", "s2", "")),
            None,
            "jq fails on a sessions list"
        );
        assert_eq!(
            open_pr_owner(bad, &ask("-", "", "")).as_deref(),
            Some("x"),
            "and reads it only with a sid"
        );
        let other = r#"{"slug":"x","state":"running","session":"w:agent-5","pr":"o/c#9","sessions":["s2"]}"#;
        assert_eq!(
            open_pr_owner(other, &ask("-", "s2", "w:agent-1")).as_deref(),
            Some("x"),
            "nor when its session: is another's"
        );
    }

    #[test]
    fn a_land_step_owns_the_pr_its_headline_names() {
        let q = concat!(
            r#"{"slug":"other","state":"running","title":"Land o/c#19"}"#,
            "\n",
            r#"{"slug":"bare","state":"queued","title":"land o/c#9 after #12"}"#,
            "\n",
            r#"{"slug":"step","state":"queued","task":"\n  Land https://github.com/O/C/pull/9 once it is green"}"#,
            "\n",
        );
        assert_eq!(open_pr_owner(q, &ask("-", "", "")).as_deref(), Some("step"));
        // One that only waits for the PR's merge, behind its review, does not own it (ar-11105).
        let waits = r#"{"slug":"w","state":"queued","title":"land o/d#1 once o/c#9 merges","awaits":"o/c#9"}"#;
        assert_eq!(open_pr_owner(waits, &ask("-", "", "")), None);
        let mut no_land = ask("-", "", "");
        no_land.keep = Keep::NotDone;
        assert_eq!(open_pr_owner(q, &no_land), None);
        no_land.fields = "";
        assert_eq!(
            open_pr_owner(r#"{"slug":"a","state":"queued","pr":"o/c#9"}"#, &no_land),
            None,
            "no fields list nothing"
        );
    }

    #[test]
    fn a_pending_protected_file_ask_is_the_wait_once_its_chain_is_clear() {
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let p = OpenPr {
            g: "1",
            state: "OPEN",
            xr: "-",
            gd: "-",
            ci: "PASS",
            pr: "9",
            oid: "abc",
            chain: "ar-1",
            islugs: "-",
            consent: "-",
            base_reds: &[],
        };
        // never ahead of its chain (ar-12226)
        let asked = OpenPr {
            consent: "XIurjr",
            ..p
        };
        assert_eq!(
            pr_wait("", &asked, "", &base, Path::new("/none")),
            "after: ar-1"
        );
        assert_eq!(
            pr_wait(
                "",
                &OpenPr { chain: "", ..asked },
                "",
                &base,
                Path::new("/none")
            ),
            "consent XIurjr"
        );
    }

    #[test]
    fn an_open_pr_waits_on_its_chain_and_a_finished_one_needs_a_transcript() {
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let p = OpenPr {
            g: "1",
            state: "OPEN",
            xr: "-",
            gd: "-",
            ci: "PASS",
            pr: "9",
            oid: "abc",
            chain: "ar-1",
            islugs: "-",
            consent: "-",
            base_reds: &[],
        };
        assert_eq!(
            pr_wait("", &p, "", &base, Path::new("/none")),
            "after: ar-1"
        );
        let closed = OpenPr {
            state: "MERGED",
            ..p
        };
        assert_eq!(pr_wait("", &closed, "", &base, Path::new("/none")), "");
        let red = OpenPr { ci: "FAIL", ..p };
        assert_eq!(pr_wait("", &red, "", &base, Path::new("/none")), "");
        let claim = Claim {
            dir: "/none",
            n: "9",
            branch: "-",
            prs: "[]",
            transcript: "/none/t.jsonl",
            plan: "-",
            others: "",
        };
        assert!(
            pr_not_here("", "-", "MERGED", "-", &claim).is_none(),
            "no transcript, no claim"
        );
        assert!(pr_not_here("", "-", "OPEN", "-", &claim).is_none());
        assert!(pr_not_here("", "-", "DRAFT", "a", &claim).is_none());
    }

    #[test]
    fn an_open_pr_a_validate_item_reviews_is_this_sessions_but_its_conflict_is_not() {
        let claim = Claim {
            dir: "/none",
            n: "9",
            branch: "-",
            prs: "[]",
            transcript: "/none/t.jsonl",
            plan: "-",
            others: "",
        };
        let review = r#"{"slug":"v","tags":"validate","review_pr":"o/r#9"}"#;
        assert_eq!(
            pr_not_here(review, "-", "OPEN", "v", &claim),
            Some("conflict")
        );
        let other = r#"{"slug":"v","tags":"validate","review_pr":"o/r#8"}"#;
        assert!(
            pr_not_here(other, "-", "OPEN", "a,v", &claim).is_none(),
            "it reviews another PR"
        );
        let failed = r#"{"slug":"v","tags":"validate","verdict":"fail"}"#;
        assert_eq!(pr_not_here(failed, "-", "OPEN", "v", &claim), Some("pr"));
        assert!(pr_not_here(r#"{"slug":"a"}"#, "-", "OPEN", "a", &claim).is_none());
    }

    #[test]
    fn a_base_red_holds_a_pr_only_while_each_workflow_red_on_it_is_red_on_the_base() {
        let s = fleet_base::test_util::Scratch::new("landing-base-red");
        let dir = s.0.display().to_string();
        agent_core::git_fixture::git(&dir, &["init", "-q"]);
        let url = "https://github.com/o/r.git";
        agent_core::git_fixture::git(&dir, &["remote", "add", "origin", url]);
        let key = s.0.join("prs").display().to_string();
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let q = r#"{"slug":"fix-base","state":"running","pr":"o/r#9"}"#;
        let wait = |pr_reds: &str, base_reds: &[&str]| {
            std::fs::write(format!("{key}.redwf"), pr_reds).unwrap();
            let base_reds: Vec<String> = base_reds.iter().map(|w| w.to_string()).collect();
            let p = OpenPr {
                g: "1",
                state: "OPEN",
                xr: "-",
                gd: &dir,
                ci: "FAIL",
                pr: "9",
                oid: "abc",
                chain: "",
                islugs: "-",
                consent: "-",
                base_reds: &base_reds,
            };
            pr_wait(q, &p, &key, &base, Path::new("/none"))
        };
        let held = "base red, owned by fix-base";
        assert_eq!(wait("9\ta.yml\n", &["a.yml"]), held);
        assert_eq!(wait("9\ta.yml\n8\tc.yml\n", &["a.yml", "b.yml"]), held);
        assert_eq!(wait("9\tc.yml\n", &["a.yml"]), "", "the base has it green");
        assert_eq!(
            wait("9\ta.yml\n9\tc.yml\n", &["a.yml"]),
            "",
            "one is its own"
        );
        assert_eq!(wait("9\ta.yml\n", &[]), "", "a green base");
        assert_eq!(wait("", &["a.yml"]), "", "no red the store can name");
    }

    /// ar-12811: #7677 sat green, held by answered ask eD0bNA until #6928, and the shepherd nudged it
    /// twice to land. The wait names the answered ask, so the bucket reads WORKING and no nudge goes.
    #[test]
    fn a_green_pr_whose_item_an_answered_ask_holds_waits_on_that_ask_and_no_other_does() {
        let dir = std::env::temp_dir().join(format!("landing-ask-hold-{}", std::process::id()));
        let f = dir.join("demo").join("eD0bNA.md");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(
            &f,
            "id: eD0bNA\nstatus: answered\nanswer: clear\nanswered_at: 2026-12-30T23:26:49-0800\n",
        )
        .unwrap();
        std::fs::write(f.with_file_name("pend.md"), "id: pend\nstatus: pending\n").unwrap();
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let p = OpenPr {
            g: "1",
            state: "OPEN",
            xr: "-",
            gd: "-",
            ci: "PASS",
            pr: "9",
            oid: "abc",
            chain: "",
            islugs: "it",
            consent: "-",
            base_reds: &[],
        };
        let held =
            r#"{"slug":"it","state":"running","ask":"eD0bNA","started":"2026-12-31T01:06:52Z"}"#;
        assert_eq!(pr_wait(held, &p, "", &base, &dir), "ask eD0bNA, answered");
        let tagged = r#"{"slug":"it","state":"running","tags":"x ask:eD0bNA=clear","started":"2026-12-31T01:06:52Z"}"#;
        assert_eq!(pr_wait(tagged, &p, "", &base, &dir), "ask eD0bNA, answered");
        // NEGATIVE CONTROLS: a pending ask reads NEEDS elsewhere, a merge approval is the go to land,
        // a red PR, a done item and an item with no ask are held by nothing.
        let pending = r#"{"slug":"it","state":"running","ask":"pend"}"#;
        assert_eq!(pr_wait(pending, &p, "", &base, &dir), "");
        let merge = r#"{"slug":"it","state":"running","merge_ask":"eD0bNA abc"}"#;
        assert_eq!(pr_wait(merge, &p, "", &base, &dir), "");
        let red = OpenPr { ci: "FAIL", ..p };
        assert_eq!(pr_wait(held, &red, "", &base, &dir), "");
        // An answer given before the item started released a start gate: nothing is held.
        let before =
            r#"{"slug":"it","state":"running","ask":"eD0bNA","started":"2026-12-31T09:00:00Z"}"#;
        assert_eq!(pr_wait(before, &p, "", &base, &dir), "");
        let done =
            r#"{"slug":"it","state":"done","ask":"eD0bNA","started":"2026-12-31T01:06:52Z"}"#;
        assert_eq!(pr_wait(done, &p, "", &base, &dir), "");
        assert_eq!(
            pr_wait(r#"{"slug":"it","state":"running"}"#, &p, "", &base, &dir),
            ""
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
