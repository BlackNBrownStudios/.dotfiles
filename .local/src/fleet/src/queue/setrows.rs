//! The board-row writes of set.sh that follow an item off a row: un-start a row it left (unstart_row, with
//! clear_shaping_row for the row a shaped-in-place return hands back), un-start the rows it no longer takes
//! (unstart_takes, its feed reader takes_feed), and re-point an item to another row (repoint_row). Each writes
//! through notes, the rows' one writer; the item is the state, so a row a write cannot reach warns and the
//! item's write stands. The native verbs call them directly; the bash verbs still left (cmd_set, settle.sh's
//! return, move.sh's row_live_owner) call the store ops below until they are ported (plan phases P166, P167).
//!
//! Exit: 0 done (lines for the caller on stdout, warnings on stderr); 1 the write failed (unstart-row prints
//! the command to run by hand on stdout; unstart-takes names each row on stderr); 64 a bad call.

use super::admitops::v;
use super::cli::{read_shared, EX_NO};
use super::owners::{self, Item};
use super::story::{self, Notes};
use super::{store, takes};
use crate::call::Call;
use crate::json::{self, Value};
use std::path::Path;

pub(crate) const OPS: [(&str, &[&str]); 4] = [
    (
        "unstart-row",
        &[
            "--row",
            "--profile",
            "--owner",
            "--why",
            "--shaped",
            "--gates",
        ],
    ),
    ("unstart-takes", &["--rows", "--held"]),
    ("takes-feed", &["--board", "--id"]),
    (
        "repoint-row",
        &[
            "--slug",
            "--file",
            "--row",
            "--profile",
            "--owner",
            "--held",
        ],
    ),
];

/// The lead fleet-dispatch's shape_brief gives the paragraph it copies onto a row it shapes in place
/// (fleet_dispatch_row_state.bats pins it): reword one and the other with it.
const SHAPE_LEAD: &str = "Shape agent row ";

/// `<board>:<id>` split at its first colon, as `${row%%:*}` and `${row#*:}` split it.
fn split(row: &str) -> (&str, &str) {
    row.split_once(':').unwrap_or((row, row))
}

/// The agent lane's flag: an owner that is empty or `agent` writes the agent sheet.
fn agent_lane(owner: &str) -> bool {
    matches!(owner, "" | "agent")
}

/// `notes ptask <board> [--owner agent] <rest...>` as the argument list story::call takes.
fn ptask<'a>(board: &'a str, agent: bool, rest: &[&'a str]) -> Vec<&'a str> {
    let mut a = vec!["ptask", board];
    if agent {
        a.extend(["--owner", "agent"]);
    }
    a.extend(rest);
    a
}

/// The words a hint gives for `notes [--profile <p> ]ptask <board> <flag> `: `${flag[*]}` reads empty for the
/// human lane, so the hint keeps its two spaces there, as the bash printed it.
fn hint_head(prof: &str, board: &str, agent: bool) -> String {
    let p = if prof.is_empty() {
        String::new()
    } else {
        format!("--profile {prof} ")
    };
    let flag = if agent { "--owner agent" } else { "" };
    format!("notes {p}ptask {board} {flag}")
}

/// takes_feed: `(profile, owner)` of the open or started row `id` on `board` in a `notes board --json` feed,
/// as `.profile // ""` and `.owner // "agent"` read them; none when no row matches.
pub fn takes_feed(feed: &Value, board: &str, id: &str) -> Option<(String, String)> {
    let row = feed.at("rows").items().iter().find(|r| {
        r.at("project").as_str() == Some(board)
            && r.at("id").as_str() == Some(id)
            && matches!(r.at("state").as_str(), Some("open" | "doing"))
    })?;
    let or = |k: &str, d: &str| {
        let x = row.at(k);
        if x.truthy() {
            x.text()
        } else {
            d.to_string()
        }
    };
    Some((or("profile", ""), or("owner", "agent")))
}

/// Row `p:k` in a `board --json` feed: whether it carries #shaping, and its details
/// without the shaping paragraph when it has one (None when there is none to drop).
fn shaping_marks(feed: &Value, p: &str, k: &str) -> (bool, Option<String>) {
    let found = feed
        .at("rows")
        .items()
        .iter()
        .find(|r| r.at("project").as_str() == Some(p) && r.at("id").as_str() == Some(k))
        .cloned()
        .unwrap_or(Value::Null);
    let had_tag = found
        .at("tags")
        .items()
        .iter()
        .any(|t| t.as_str() == Some("shaping"));
    let details: Vec<String> = found
        .at("details")
        .items()
        .iter()
        .map(Value::text)
        .collect();
    let had_para = details.iter().any(|d| d.starts_with(SHAPE_LEAD));
    let kept = had_para.then(|| {
        let rest: Vec<&str> = details
            .iter()
            .filter(|d| !d.starts_with(SHAPE_LEAD))
            .map(String::as_str)
            .collect();
        rest.join("\n")
    });
    (had_tag, kept)
}

/// clear_shaping_row: a row shaped in place goes back without what shaping left on it, the `shaping` tag
/// and the "Shape agent row" paragraph brief_to_row copied onto it (fleet-dispatch shape_brief). Left on,
/// the row's next worker reads "Change no code" as its task and dispatch shapes it again (bk-343, ar-8899).
/// Reads the row as it is now, so a row with neither is no write; a row whose only detail was the paragraph
/// gets an empty brief, which notes writes as no detail lines. `Err` says what stayed on the row, a line each.
pub fn clear_shaping_row(
    n: &dyn Notes,
    row: &str,
    prof: &str,
    owner: &str,
) -> Result<(), Vec<String>> {
    let (p, k) = split(row);
    let agent = agent_lane(owner);
    let (rc, out) = story::call(n, prof, &["board", "--json", "--id", k]);
    if rc != 0 {
        return Err(vec![format!(
            "agent-queue: row {k} on {p} was not read, so its shaping paragraph stays on it"
        )]);
    }
    let Some(feed) = json::parse(&out) else {
        return Err(vec![format!(
            "agent-queue: row {k} on {p} was not parsed, so its shaping paragraph stays on it"
        )]);
    };
    let (had_tag, kept) = shaping_marks(&feed, p, k);
    let head = hint_head(prof, p, agent);
    let mut err = Vec::new();
    if let Some(kept) = kept {
        let brief = format!("--brief={kept}");
        let args = ptask(p, agent, &["edit", k, "--allow-unbriefed", &brief]);
        if story::call(n, prof, &args).0 != 0 {
            err.push(format!("agent-queue: row {k} on {p} kept its \"Shape agent row\" paragraph: {head} edit {k} --allow-unbriefed --brief <its details without it>"));
        }
    }
    if had_tag {
        let args = ptask(p, agent, &["tag", "--remove", "shaping", k]);
        if story::call(n, prof, &args).0 != 0 {
            err.push(format!(
                "agent-queue: row {k} on {p} kept its #shaping tag: {head} tag --remove shaping {k}"
            ));
        }
    }
    if err.is_empty() {
        Ok(())
    } else {
        Err(err)
    }
}

/// What unstart_row did: un-started (or dropped), or not, with the command to run by hand.
#[derive(Debug, Default, PartialEq)]
pub struct Unstarted {
    pub ok: bool,
    /// The command that un-starts (or drops) the row by hand: UNSTART_HINT.
    pub hint: String,
    /// What a shaped row's clean left on it, a line each.
    pub warn: Vec<String>,
}

/// unstart_row: un-start the board row `row` through notes on its profile and lane (the agent owner's flag as
/// mark_row gives it); given a `why`, drop it undelivered instead (return --drop). `shaped`: the row a
/// shaped-in-place return hands back (cmd_return), cleaned first (clear_shaping_row); one that cannot be stays
/// started, so no pass reads it open with "Change no code" on it (ar-8899). `gates`, the tags a return just put
/// on it (space-separated): one an `after/`, `at/` or `ask/` gate holds is un-started and moved into its
/// sheet's `## Waiting` in one write (`ptask wait --unstart`), so it is never open and held on the board.
pub fn unstart_row(
    n: &dyn Notes,
    row: &str,
    prof: &str,
    owner: &str,
    why: &str,
    shaped: bool,
    gates: &str,
) -> Unstarted {
    let (board, id) = split(row);
    let agent = agent_lane(owner);
    let waits = gates
        .split_whitespace()
        .any(|t| super::waiting::waiting_gate(t.trim_start_matches('#')));
    let verb = match (why.is_empty(), waits) {
        (false, _) => "drop",
        (true, true) => "wait --unstart",
        (true, false) => "unstart",
    };
    let tail = if why.is_empty() { "" } else { " --why <why>" };
    let mut done = Unstarted {
        hint: format!("{} {verb} {id}{tail}", hint_head(prof, board, agent)),
        ..Unstarted::default()
    };
    if shaped {
        if let Err(w) = clear_shaping_row(n, row, prof, owner) {
            done.warn = w;
            return done;
        }
    }
    if !n.present() {
        return done;
    }
    let mut rest: Vec<&str> = verb.split(' ').collect();
    rest.push(id);
    if !why.is_empty() {
        rest.extend(["--why", why]);
    }
    done.ok = story::call(n, prof, &ptask(board, agent, &rest)).0 == 0;
    done
}

/// unstart_takes: each taken row `<board>:<id>` un-started under its own profile and owner, unless a live item
/// still takes or works it (`owner_of`, live_owner row). A row no longer open is left. `Err` names each row a
/// write did not reach, or says the feed was not read.
pub fn unstart_takes(
    n: &dyn Notes,
    owner_of: &dyn Fn(&str) -> bool,
    rows: &[String],
) -> Result<(), Vec<String>> {
    if !n.present() {
        return Ok(());
    }
    let (rc, out) = story::call(n, "", &["board", "--json"]);
    if rc != 0 {
        return Err(vec![
            "agent-queue: taken rows not un-started: notes board --json failed".into(),
        ]);
    }
    let feed = json::parse(&out).unwrap_or(Value::Null);
    let mut err = Vec::new();
    for t in rows {
        if owner_of(t) {
            continue;
        }
        let (board, id) = split(t);
        let Some((prof, owner)) = takes_feed(&feed, board, id) else {
            continue;
        };
        let agent = owner == "agent";
        if story::call(n, &prof, &ptask(board, agent, &["unstart", id])).0 != 0 {
            err.push(format!(
                "agent-queue: taken row {id} on {board} not un-started: {} unstart {id}",
                hint_head(&prof, board, agent)
            ));
        }
    }
    if err.is_empty() {
        Ok(())
    } else {
        Err(err)
    }
}

/// What repoint_row prints for its caller and warns of, a line each.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub out: Vec<String>,
    pub err: Vec<String>,
}

/// repoint_row: an active item re-pointed to another row (`set row=` or `from=board:`) no longer works `row`
/// (on `prof` and `owner`, as it was before the set), so that row is un-started now instead of reading as
/// board_orphan_started until reap's orphan pass, and the row it works now is marked as a move to its state
/// would mark it (mark_row). A row another active item names (`items`, none when the queue was not read) is
/// that item's, and a done item's rows are its close's business.
pub fn repoint_row(
    n: &dyn Notes,
    items: Option<&[Item]>,
    dir: &Path,
    who: (&str, &str),
    row: &str,
    prof: &str,
    owner: &str,
) -> Said {
    let (slug, f) = who;
    let mut said = Said::default();
    let state = store::state_of(dir, f);
    if state == "done" || !n.present() {
        return said;
    }
    let (board, id) = split(row);
    let Some(items) = items else {
        said.err.push(format!(
            "agent-queue: {slug} left row {id}, not un-started: the queue could not be read"
        ));
        return said;
    };
    if !items.iter().any(|i| i.row == row && i.slug != slug) {
        let u = unstart_row(n, row, prof, owner, "", false, "");
        if u.ok {
            said.out.push(format!(
                "{slug}: board row {id} on {board} un-started, the item works another row"
            ));
        } else {
            said.err.push(format!("agent-queue: {slug} left board row {id} on {board}, not un-started; if it is still started: {}", u.hint));
        }
    }
    let verb = if state == "queued" { "start" } else { "run" };
    said.err.extend(takes::mark_row(n, f, verb));
    said
}

/// The active items, read under the shared queue lock unless the caller holds one (`--held`); none when the
/// read failed or the lock stayed busy, as a `$(collect_rows ...)` that failed read.
fn items(c: &Call) -> Result<Option<Vec<Item>>, String> {
    let dir = Path::new(c.need("--dir")?);
    Ok(match read_shared(c, dir, || owners::active_items(dir)) {
        Ok(Ok(v)) => Some(v),
        _ => None,
    })
}

pub(crate) fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    match c.op.as_str() {
        "unstart-row" => op_unstart_row(c, n),
        "unstart-takes" => op_unstart_takes(c, n),
        "takes-feed" => op_takes_feed(c),
        "repoint-row" => op_repoint_row(c, n),
        _ => unreachable!("an op outside OPS"),
    }
}

fn op_unstart_row(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let row = c.need("--row")?;
    let shaped = !row.is_empty() && v(c, "--shaped") == row;
    let (prof, owner, why) = (v(c, "--profile"), v(c, "--owner"), v(c, "--why"));
    let u = unstart_row(n, row, prof, owner, why, shaped, v(c, "--gates"));
    u.warn.iter().for_each(|l| eprintln!("{l}"));
    if u.ok {
        return Ok(0);
    }
    println!("{}", u.hint);
    Ok(EX_NO)
}

fn op_unstart_takes(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let rows: Vec<String> = v(c, "--rows")
        .split_whitespace()
        .map(String::from)
        .collect();
    // A queue that cannot be read stops the command, as live_owner's store_rc stopped it.
    let Some(live) = items(c)? else {
        return Err("could not read the queue for the rows' owners".into());
    };
    let owner_of = |t: &str| story::row_owner(&live, t, "").is_ok_and(|o| o.is_some());
    match unstart_takes(n, &owner_of, &rows) {
        Ok(()) => Ok(0),
        Err(e) => {
            e.iter().for_each(|l| eprintln!("{l}"));
            Ok(EX_NO)
        }
    }
}

fn op_takes_feed(c: &Call) -> Result<i32, String> {
    let feed = json::parse(&super::setops::stdin()).unwrap_or(Value::Null);
    if let Some((prof, owner)) = takes_feed(&feed, c.need("--board")?, c.need("--id")?) {
        println!("{prof}\x1f{owner}");
    }
    Ok(0)
}

fn op_repoint_row(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let live = items(c)?;
    let item = (c.need("--slug")?, c.need("--file")?);
    let (row, prof, owner) = (c.need("--row")?, v(c, "--profile"), v(c, "--owner"));
    let said = repoint_row(n, live.as_deref(), dir, item, row, prof, owner);
    said.out.iter().for_each(|l| println!("{l}"));
    said.err.iter().for_each(|l| eprintln!("{l}"));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;

    const FEED: &str = r#"{"rows":[
        {"project":"ar","id":"ar-1","state":"doing","profile":"lab","owner":"human"},
        {"project":"ar","id":"ar-2","state":"open"},
        {"project":"ar","id":"ar-3","state":"done","profile":"lab"},
        {"project":"gm","id":"ar-1","state":"open","owner":""}]}"#;

    #[test]
    fn takes_feed_reads_an_open_or_started_row_with_its_defaults() {
        let f = json::parse(FEED).unwrap();
        assert_eq!(
            takes_feed(&f, "ar", "ar-1"),
            Some(("lab".into(), "human".into()))
        );
        assert_eq!(
            takes_feed(&f, "ar", "ar-2"),
            Some((String::new(), "agent".into()))
        );
        assert_eq!(takes_feed(&f, "ar", "ar-3"), None, "a closed row is none");
        // An empty owner is a value to jq's `//`, not a missing one.
        assert_eq!(
            takes_feed(&f, "gm", "ar-1"),
            Some((String::new(), String::new()))
        );
        assert_eq!(takes_feed(&Value::Null, "ar", "ar-1"), None);
    }

    #[test]
    fn unstart_row_unstarts_or_drops_and_says_the_command_by_hand() {
        let n = Fake::new(&[]);
        let u = unstart_row(&n, "ar:ar-9", "lab", "", "", false, "");
        assert!(u.ok);
        assert_eq!(
            u.hint,
            "notes --profile lab ptask ar --owner agent unstart ar-9"
        );
        assert_eq!(
            *n.calls.borrow(),
            ["lab|ptask ar --owner agent unstart ar-9"]
        );
        let n = Fake::new(&[("drop", 1, "")]);
        let u = unstart_row(&n, "ar:ar-9", "", "human", "gone", false, "after/ar-1");
        assert!(!u.ok);
        assert_eq!(u.hint, "notes ptask ar  drop ar-9 --why <why>");
        assert!(n.saw("ptask ar drop ar-9 --why gone"));
        // A return that gated the row on a waiting gate un-starts it into Waiting in one write.
        let n = Fake::new(&[]);
        let u = unstart_row(&n, "ar:ar-9", "", "", "", false, "hold/x after/ar-1");
        assert!(u.ok);
        assert_eq!(u.hint, "notes ptask ar --owner agent wait --unstart ar-9");
        assert_eq!(
            *n.calls.borrow(),
            ["|ptask ar --owner agent wait --unstart ar-9"]
        );
    }

    #[test]
    fn a_shaped_row_is_cleaned_first_and_a_failed_clean_leaves_it_started() {
        let feed = r#"{"rows":[{"project":"ar","id":"ar-9","tags":["shaping","size/s"],"details":["keep me","Shape agent row ar-9: change no code"]}]}"#;
        let n = Fake::new(&[("board --json --id ar-9", 0, feed)]);
        let u = unstart_row(&n, "ar:ar-9", "", "agent", "", true, "");
        assert!(u.ok, "{:?}", u.warn);
        assert!(n.saw("ptask ar --owner agent edit ar-9 --allow-unbriefed --brief=keep me"));
        assert!(n.saw("ptask ar --owner agent tag --remove shaping ar-9"));
        assert!(n.saw("ptask ar --owner agent unstart ar-9"));
        let n = Fake::new(&[("board --json --id ar-9", 0, feed), ("tag --remove", 1, "")]);
        let u = unstart_row(&n, "ar:ar-9", "", "agent", "", true, "");
        assert!(!u.ok);
        assert_eq!(u.warn, ["agent-queue: row ar-9 on ar kept its #shaping tag: notes ptask ar --owner agent tag --remove shaping ar-9"]);
        assert!(
            !n.saw("unstart ar-9"),
            "a row whose clean failed stays started"
        );
        // A row with neither the tag nor the paragraph is no write.
        let n = Fake::new(&[("board --json --id ar-9", 0, r#"{"rows":[]}"#)]);
        assert!(unstart_row(&n, "ar:ar-9", "", "", "", true, "").ok);
        assert!(!n.saw("edit") && !n.saw("tag --remove"));
    }

    #[test]
    fn unstart_takes_skips_an_owned_or_closed_row_and_names_a_failed_one() {
        let n = Fake::new(&[("board --json", 0, FEED), ("unstart ar-2", 1, "")]);
        let rows = ["ar:ar-1", "ar:ar-2", "ar:ar-3", "gm:ar-1"].map(String::from);
        let owned = |t: &str| t == "gm:ar-1";
        let e = unstart_takes(&n, &owned, &rows).unwrap_err();
        assert_eq!(e, ["agent-queue: taken row ar-2 on ar not un-started: notes ptask ar --owner agent unstart ar-2"]);
        assert!(
            n.saw("lab|ptask ar unstart ar-1"),
            "a human row goes on its own sheet"
        );
        assert!(!n.saw("unstart ar-3") && !n.saw("ptask gm"));
        let n = Fake::new(&[("board --json", 1, "")]);
        assert_eq!(
            unstart_takes(&n, &|_| false, &rows).unwrap_err(),
            ["agent-queue: taken rows not un-started: notes board --json failed"]
        );
    }
}
