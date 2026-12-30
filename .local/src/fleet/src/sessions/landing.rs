//! The landing reads of a session's open PR: whether a train wait lapsed (nobody lands the train),
//! the board rows a held PR keeps waiting (its critical path), the item that owns a PR (a land
//! step or an item whose `pr:` lists it), the wait an open PR reads (its train, the landing queue,
//! the slot holder, its chain, its validate verdict, GitHub's merge queue, a base red another item
//! owns) and whether a row's branch PR is this session's work. The PR-store files they read are
//! filled by the bash (`prs_fill`) before it calls them.

use super::git::{self, Base};
use super::proof::{self, Claim, Head};
use super::prs;
use crate::json::{self, Value};
use crate::queue::owners::Item;
use agent_core::forge::remote;
use std::path::Path;

/// Something lands open train `n` of `dir`'s repo: its own CI is not finished in the PR store
/// `key` (a row whose second column is `n` and fourth is not PASS or FAIL, or no row, or no file),
/// or the pid train.py land recorded for it (`<drivers>/driver-<sha1 of origin's URL, 10>-<n>`) is
/// alive and still a train.py (a recycled pid is not). An empty key (no store) lands nothing.
fn train_landing(key: &str, drivers: &str, dir: &str, n: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    let ci = std::fs::read_to_string(key).ok().and_then(|t| {
        t.lines().find_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.get(1) == Some(&n)).then(|| f.get(3).copied().unwrap_or("").to_string())
        })
    });
    if !matches!(ci.as_deref(), Some("PASS" | "FAIL")) {
        return true;
    }
    let Some(url) = remote::git(dir, &["config", "remote.origin.url"]).filter(|u| !u.is_empty())
    else {
        return false;
    };
    let sha = crate::sha1::hex(url.as_bytes());
    let file = Path::new(drivers).join(format!("driver-{}-{n}", &sha[..10]));
    let Ok(pid) = std::fs::read_to_string(file) else {
        return false;
    };
    let pid = pid.trim_end_matches('\n');
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && std::fs::read(format!("/proc/{pid}/cmdline"))
            .is_ok_and(|c| c.windows(8).any(|w| w == b"train.py"))
}

/// A session's train wait and what holds it: `wait` and `land` (collect's wait_on and land_wait),
/// its host (`-` for this machine), its queue gate minutes (`-` for none), its open job, its clone,
/// and the PR store `key` and train driver dir.
pub struct TrainWait<'a> {
    pub wait: &'a str,
    pub land: &'a str,
    pub host: &'a str,
    pub qwait: &'a str,
    pub job: &'a str,
    pub dir: &'a str,
    pub key: &'a str,
    pub drivers: &'a str,
}

/// `wait`, or `lapsed <wait>` for a train wait with no gate of the session's own and nobody landing
/// the train (`train_landing`): its gate-and-land exited and the train sits, so the session
/// restarts it (ar-5089). A live gate, test or build of its own keeps the wait, and so does a host
/// row, whose processes and lander are not readable here.
pub fn train_lapse(t: &TrainWait) -> String {
    let lapsed = t.wait.strip_prefix("train #").is_some_and(|n| {
        t.wait == t.land
            && t.host == "-"
            && t.qwait == "-"
            && !matches!(t.job, "queue" | "gate" | "test" | "build")
            && !train_landing(t.key, t.drivers, t.dir, n)
    });
    if lapsed {
        format!("lapsed {}", t.wait)
    } else {
        t.wait.to_string()
    }
}

/// `<gating row id> TAB <id> TAB <priority>` of each open #high or #urgent row of the board JSON
/// gated #after/<row id>, one a line. A board it cannot read names no rows.
fn after_high_rows(board: &str) -> String {
    let mut out = String::new();
    let rows = json::parse(board).map(|b| b.at("rows").items().to_vec());
    for row in rows.unwrap_or_default() {
        let p = row.at("priority").as_str().unwrap_or("");
        if row.at("state").as_str() != Some("open") || !matches!(p, "high" | "urgent") {
            continue;
        }
        let Ok(id) = json::tsv_cell(row.at("id")) else {
            continue;
        };
        let tags = row.at("tags").items().iter().filter_map(Value::as_str);
        for gate in tags.filter_map(|t| t.strip_prefix("after/")) {
            out.push_str(&format!("{gate}\t{id}\t{p}\n"));
        }
    }
    out
}

/// The open #high and #urgent board rows gated #after/<row>, as `<id> #<priority>` joined by
/// commas, or `-`: the rows a session's held PR keeps waiting. One board read a pass (`cache`'s
/// `board.json`, read into `after_high`).
fn critical_rows(cache: &str, row: &str) -> String {
    let file = Path::new(cache).join("after_high");
    let board = || {
        after_high_rows(
            &std::fs::read_to_string(Path::new(cache).join("board.json")).unwrap_or_default(),
        )
    };
    let rows = git::pass_fill(&file, board);
    let named: Vec<String> = rows
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f[0] == row)
                .then(|| format!("{} #{}", f.get(1).unwrap_or(&""), f.get(2).unwrap_or(&"")))
        })
        .collect();
    if named.is_empty() {
        "-".into()
    } else {
        named.join(",")
    }
}

/// `<rows> TAB <place>`, or `- TAB -`: a PR held by the landing slot (`land`, collect's wait_on)
/// whose item came from board row `irow` (`project:id`, `-` for none) is the critical path of the
/// #high and #urgent rows gated #after/ on that row, and where it stands: the train it rides, the
/// slot holder that refused it, else its place in the PR store `key` (ar-3761).
pub fn critical_of(cache: &str, key: &str, land: &str, irow: &str, pr: &str) -> String {
    if land.is_empty() || irow == "-" {
        return "-\t-".into();
    }
    let crit = critical_rows(cache, irow.split_once(':').map_or(irow, |(_, id)| id));
    let place = if crit == "-" {
        "-".to_string()
    } else if land.starts_with("train #") {
        format!("rides {land}")
    } else if land.starts_with("slot holder #") {
        format!("behind the {land}")
    } else {
        prs::queue_place(key, pr)
    };
    format!("{crit}\t{place}")
}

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
        Keep::Live => crate::queue::store::ACTIVE.contains(&state.as_str()),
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
/// `after:` item its item waits on (empty for none), the row's item slugs (`-` for none) and its
/// base's health.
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
    pub health: &'a str,
    /// The pending ask its protected file waits on (ask/consent.rs waiting), or "-".
    pub consent: &'a str,
}

/// Where the PR waits for the landing slot: the open train it rides, the landing queue
/// (`queue_label` set and its CI not red), or the slot holder that refused it while its CI runs.
fn landing_wait(p: &OpenPr, key: &str, queue_label: &str) -> String {
    if p.gd == "-" {
        return String::new();
    }
    let train = (p.oid != "-")
        .then(|| prs::train_of(key, p.gd, p.pr, p.oid))
        .flatten();
    if let Some(n) = train.filter(|n| !n.is_empty()) {
        return format!("train #{n}");
    }
    if p.ci != "FAIL" && !queue_label.is_empty() && prs::queued_in(key, p.pr) {
        return "the landing queue".into();
    }
    match prs::refused_wait(key, p.pr) {
        Some(h) if p.ci == "PENDING" && !h.is_empty() => format!("slot holder #{h}"),
        _ => String::new(),
    }
}

/// The landing-slot wait, then the wait the bucket reads (each empty for none). A green or
/// unknown-CI PR with no landing wait waits on its chain, else carries its item's validate verdict
/// (ar-5286), else waits on the human's yes to its protected file (ar-12226), else on GitHub's merge queue (ar-9157). A red PR on a RED base that another
/// item claims waits on that item (ar-1513). `q` is the queue lines, `key` the PR store.
pub fn pr_wait(q: &str, p: &OpenPr, key: &str, queue_label: &str, base: &Base) -> [String; 2] {
    if p.g != "1" || p.state != "OPEN" || p.xr != "-" {
        return Default::default();
    }
    let land = landing_wait(p, key, queue_label);
    let mut w = land.clone();
    if w.is_empty() && !matches!(p.ci, "FAIL" | "PENDING" | "NOSTART") {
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
        // After the agents' own holds, which stay theirs to clear: then only the human's yes lands it.
        if w.is_empty() && p.consent != "-" {
            w = format!("ask {}", p.consent);
        }
        if w.is_empty() && p.gd != "-" && prs::merge_queued(key, p.pr) {
            w = "GitHub's merge queue".into();
        }
    }
    if w.is_empty() && p.ci == "FAIL" && p.health == "RED" && p.gd != "-" {
        if let Some(h) = base_red_owner(q, p.gd, p.pr, p.islugs).filter(|h| !h.is_empty()) {
            w = format!("base red, owned by {h}");
        }
    }
    [land, w]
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
    use crate::test_util::{write, Scratch};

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
    fn a_train_wait_lapses_when_nobody_lands_the_train() {
        let s = Scratch::new("landing-train");
        let key = s.0.join("prs");
        write(&key, "x\t4\ty\tPASS\nx\t5\ty\tPENDING\n");
        let (key, drivers) = (key.display().to_string(), s.0.display().to_string());
        let mut t = TrainWait {
            wait: "train #4",
            land: "train #4",
            host: "-",
            qwait: "-",
            job: "",
            dir: "/none",
            key: &key,
            drivers: &drivers,
        };
        assert_eq!(
            train_lapse(&t),
            "lapsed train #4",
            "a finished train with no clone to name its lander"
        );
        t.job = "gate";
        assert_eq!(train_lapse(&t), "train #4", "its own gate keeps the wait");
        t.job = "";
        t.wait = "train #5";
        t.land = "train #5";
        assert_eq!(
            train_lapse(&t),
            "train #5",
            "a train whose CI runs is landing"
        );
        t.wait = "train #6";
        t.land = "train #6";
        assert_eq!(
            train_lapse(&t),
            "train #6",
            "a train the store has not reported on is landing"
        );
        t.key = "";
        assert_eq!(train_lapse(&t), "lapsed train #6", "no store lands nothing");
        t.host = "box";
        assert_eq!(train_lapse(&t), "train #6", "a host row keeps the wait");
        t.wait = "the landing queue";
        assert_eq!(train_lapse(&t), "the landing queue");
    }

    #[test]
    fn a_held_pr_is_the_critical_path_of_the_rows_gated_after_its_row() {
        let s = Scratch::new("landing-critical");
        let board = r#"{"rows":[
            {"id":"ar-2","state":"open","priority":"high","tags":["after/ar-1","x",3]},
            {"id":"ar-3","state":"open","priority":"urgent","tags":["after/ar-1"]},
            {"id":"ar-4","state":"open","priority":"low","tags":["after/ar-1"]},
            {"id":"ar-5","state":"done","priority":"high","tags":["after/ar-1"]},
            {"id":"ar-6","state":"open","priority":"high","tags":["after/ar-9"]}]}"#;
        write(&s.0.join("board.json"), board);
        let cache = s.0.display().to_string();
        let of = |land: &str, irow: &str| critical_of(&cache, "", land, irow, "7");
        assert_eq!(
            of("train #3", "agent-runtime:ar-1"),
            "ar-2 #high,ar-3 #urgent\trides train #3"
        );
        assert_eq!(
            of("slot holder #8", "agent-runtime:ar-1"),
            "ar-2 #high,ar-3 #urgent\tbehind the slot holder #8"
        );
        assert_eq!(
            of("the landing queue", "agent-runtime:ar-1"),
            "ar-2 #high,ar-3 #urgent\twaiting its landing turn"
        );
        assert_eq!(of("train #3", "agent-runtime:ar-7"), "-\t-");
        assert_eq!(of("", "agent-runtime:ar-1"), "-\t-");
        assert_eq!(of("train #3", "-"), "-\t-");
        write(&s.0.join("board.json"), "");
        assert_eq!(
            of("train #3", "p:ar-9"),
            "ar-6 #high\trides train #3",
            "one board read a pass"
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
            health: "-",
            consent: "-",
        };
        // never ahead of its chain (ar-12226)
        let asked = OpenPr {
            consent: "XIurjr",
            ..p
        };
        assert_eq!(
            pr_wait("", &asked, "", "", &base),
            [String::new(), "after: ar-1".into()]
        );
        assert_eq!(
            pr_wait("", &OpenPr { chain: "", ..asked }, "", "", &base),
            [String::new(), "ask XIurjr".into()]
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
            health: "-",
            consent: "-",
        };
        assert_eq!(
            pr_wait("", &p, "", "", &base),
            [String::new(), "after: ar-1".into()]
        );
        let closed = OpenPr {
            state: "MERGED",
            ..p
        };
        assert_eq!(
            pr_wait("", &closed, "", "", &base),
            [String::new(), String::new()]
        );
        let red = OpenPr { ci: "FAIL", ..p };
        assert_eq!(
            pr_wait("", &red, "", "", &base),
            [String::new(), String::new()]
        );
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
}
