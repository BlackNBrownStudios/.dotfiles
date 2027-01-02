//! A triage pass's reads and the rows it closes. `Snap` is the pass's one read of each source (ar-7459:
//! reading them twice cost about 12s a pass): the board with its backfilled causes, the group members,
//! the queue, the holds, and what is red. `retire` closes each check(watch), check(alert), fix(hold),
//! fix(logs), fix(unit), fix(runner) or check(red) row nobody works whose key left what is red now and
//! whose cause group has no member left in it, so a recovered fault stops reading as a red; if it comes
//! back, triage files it again.
//!
//! Only a reading that says "not red" closes a row. These stay open: every row when the queue or the
//! board cannot be read, a watch whose probe could not run (ERROR), a watch row until its watch has read
//! OK for TRIAGE_CLEAR_HOLD seconds (settle.rs watch_stays), a log row the recent runs do not read as
//! recovered (its error in a newest run, too few runs, no ledger), every hold row when a repo's runs
//! could not be read, every unit row when systemctl cannot list the failed units, every alert row until
//! three readings of the alert watch in a row are without its alert (alerts_held), a runner row unless
//! its runner's last-outcome reads a verdict that is not FAILED or STALLED, every check(red) row when
//! TRIAGE_RED_CMD failed, and a ci- hold whose merge has left the REDS_DAYS window. A row that fails to
//! close is said and tried again next pass: retiring never stops new reds being filed. An alert's started
//! row whose items no run has started closes too, each item dropped first, so a fault that cleared on its own
//! opens no session (ar-13569).
//!
//! A row's key is read off its fleet-bench cause (cause_key) and the row closed by its id, so a row
//! someone retitled still retires (ar-9808), on the human sheet as on the agent board.

use super::upsert::Row;
use super::{family, upsert_run, WRITER};
use crate::bench::native::reds::{self, live};
use crate::bench::{routes, triage};
use fleet_base::call::say;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::collections::HashSet;
use std::path::Path;

/// What one pass read, each source once.
pub(super) struct Snap {
    pub t: i64,
    /// Each open keyed row with its lane: `agent` for the agent board, `-` for the human sheet.
    pub board: Vec<(String, Row)>,
    pub board_read: bool,
    /// board_members' lines, `id TAB key`, less the keys a row of their own holds.
    pub members: String,
    pub members_read: bool,
    /// The queue items, a JSON array.
    pub items: Value,
    pub items_read: bool,
    pub holds: Vec<Value>,
    pub holds_read: bool,
    pub red_read: bool,
    pub watch: Result<triage::WatchReds, String>,
}

impl Snap {
    pub(super) fn new(t: i64) -> Snap {
        Snap {
            t,
            board: Vec::new(),
            board_read: false,
            members: String::new(),
            members_read: true,
            items: Value::Arr(Vec::new()),
            items_read: true,
            holds: Vec::new(),
            holds_read: true,
            red_read: true,
            watch: Err(String::new()),
        }
    }
}

/// What a retire pass is given besides the snapshot.
pub(super) struct Ctx<'a> {
    pub dry: bool,
    pub board: &'a str,
    pub watch_state: &'a str,
    pub routes: &'a routes::Ctx,
    /// The pass's log read: Some(lines), or None when runs.jsonl could not be read.
    pub log: Option<&'a str>,
    /// The first column of every row the pass built.
    pub keys: &'a str,
}

/// The keys of every watch at TRIP or ERROR; a read that failed says nothing is live, so it would
/// close every watch row still red.
pub(super) fn watch_keys(w: &Result<triage::WatchReds, String>) -> Result<String, String> {
    match w {
        Ok(r) => Ok(format!("{}{}", r.keys("TRIP"), r.keys("ERROR"))),
        Err(_) => Err("retire: cannot read the watch keys".to_string()),
    }
}

/// The open rows of `board`, with the lane each is on, backfilled: a row filed before rows carried a
/// cause (ar-9808) gets the cause board_upsert gives its key, on its lane (notes `edit --cause`, which
/// only a fleet-bench process may write, so it names that writer as board_upsert's add does) and in
/// the rows kept, so this pass retires it by that cause. A dry run says "backfill: <id> cause:<cause>
/// (<key>)" per row and writes nothing; every message goes to stderr. A row whose stamp fails, or whose
/// key is too long for a cause, stays uncaused, so no pass retires it or files over it by title.
pub(super) fn backfill(board: &str, dry: bool, rows: &mut [(String, Row)]) {
    let key_re = Ere::new(fleet_store::board_keys::BOARD_KEY_ERE);
    for (scope, r) in rows.iter_mut() {
        if !r.cause.is_empty() {
            continue;
        }
        let Some(span) = key_re
            .captures(&r.text)
            .and_then(|g| g.get(1).copied().flatten())
        else {
            continue;
        };
        // a runner's key carries the space after `is` (fix(runner): gc is ): cut it, so the cause
        // matches board_upsert's pass key (fix.runner:gc+is, never fix.runner:gc+is+)
        let key = &r.text[span.0..span.1];
        let key = key.strip_suffix(' ').unwrap_or(key).to_string();
        let Some(id) = r.id() else {
            say(WRITER, &format!("backfill: no id on {key}"));
            continue;
        };
        let Some(c) = fleet_store::board_keys::key_cause(&key) else {
            say(WRITER, &format!("backfill: {key} is too long for a cause"));
            continue;
        };
        if dry {
            eprintln!("backfill: {id} cause:{c} ({key})");
        } else {
            let mut args = vec!["ptask", board];
            if scope != "-" {
                args.extend(["--owner", scope.as_str()]);
            }
            args.extend([
                "edit",
                id.as_str(),
                "--cause",
                c.as_str(),
                "--origin",
                WRITER,
            ]);
            if upsert_run::call(&args, Some(WRITER)).0 != 0 {
                say(WRITER, &format!("backfill: could not stamp {id} ({key})"));
                continue;
            }
        }
        r.cause = c;
        r.origin = WRITER.to_string();
    }
}

/// members_unowned: the `id TAB key` lines of `members` whose key has no open fleet-bench row of its
/// own. A member filed on its own row since is that row's, not the older group row's, so a detail line
/// that named it once neither holds that row open nor takes its filings.
pub(super) fn members_unowned(members: &str, board: &[(String, Row)]) -> String {
    members
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, k)| !k.is_empty())
        .filter(|(_, k)| {
            let Some(c) = fleet_store::board_keys::key_cause(k) else {
                return true;
            };
            !board
                .iter()
                .any(|(_, r)| r.cause == c && r.origin == WRITER)
        })
        .map(|(id, k)| format!("{id}\t{k}\n"))
        .collect()
}

/// group_live: whether a member read off row `id` is live, or the members could not be read
/// (unknown is not cleared). A cause group's row is marked by its lead's key, so a lead that recovered
/// closed the row while its runner member was still red, and the next pass filed it again (ar-9866).
fn group_live(s: &Snap, id: &str, live: &HashSet<String>) -> bool {
    !s.members_read
        || s.members
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .any(|(i, k)| i == id && live.contains(k))
}

/// runner_cleared: the verdicts give the runner one, and not FAILED or STALLED. A runner this machine
/// does not read, or reads no verdict of, keeps its row.
fn runner_cleared(name: &str, verdicts: &str) -> bool {
    verdicts.lines().any(|l| {
        let mut f = l.split('\t');
        f.next() == Some(name)
            && f.next()
                .is_some_and(|v| !matches!(v, "" | "FAILED" | "STALLED"))
    })
}

/// What a pass read that decides whether a row's red is gone.
struct Reads<'a> {
    live: HashSet<String>,
    all_held: bool,
    recent: Option<HashSet<String>>,
    units_read: bool,
    verdicts: String,
    slugs: HashSet<&'a str>,
}

impl<'a> Reads<'a> {
    fn new(c: &Ctx, s: &'a Snap, keys: String, held: &str) -> Reads<'a> {
        let recur = crate::bench::native::conf::whole("BENCH_GUARD_RECUR")
            .unwrap_or(0)
            .max(0) as usize;
        let recent = c.log.map(|lines| {
            let kept = triage::logs(lines.as_bytes(), recur).recent(recur);
            String::from_utf8_lossy(&kept)
                .lines()
                .map(str::to_string)
                .collect()
        });
        let all_held = held.trim_end_matches('\n') == "*";
        let mut keys = keys;
        // with every alert held, a cause group's alert members are held too, whatever leads its row
        if all_held {
            for (_, k) in s.members.lines().filter_map(|l| l.split_once('\t')) {
                if k.starts_with("check(alert): ") {
                    keys.push_str(&format!("\n{k}"));
                }
            }
        }
        let sd = live::state_dir();
        Reads {
            live: format!("{}\n{keys}\n{held}\n", c.keys)
                .to_lowercase()
                .lines()
                .map(str::to_string)
                .collect(),
            all_held,
            recent,
            units_read: live::failed_units().is_some(),
            verdicts: if sd.as_os_str().is_empty() {
                String::new()
            } else {
                live::runner_verdicts(&sd)
            },
            slugs: s.items.items().iter().map(|i| i.str_at("slug")).collect(),
        }
    }

    /// Whether the kind-specific read says `key`'s fault is still there, or cannot be told this pass.
    fn kind_holds(&self, s: &Snap, key: &str, raw: &str) -> bool {
        if let Some(name) = key.strip_prefix("fix(logs): ") {
            let runner = name.split(' ').next().unwrap_or("");
            let Some(recent) = &self.recent else {
                return true;
            };
            if !recent.contains(&format!("runner {runner}")) || recent.contains(key) {
                return true;
            }
        }
        if key.starts_with("fix(unit): ") && !self.units_read {
            return true;
        }
        // unset means no red read this pass, so no check(red) row retires
        if key.starts_with("check(red): ") && !s.red_read {
            return true;
        }
        if let Some(name) = key
            .strip_prefix("fix(runner): ")
            .and_then(|rest| rest.split_once(' '))
            .filter(|(n, after)| !n.is_empty() && after.starts_with("is"))
            .map(|(n, _)| n)
        {
            if !runner_cleared(name, &self.verdicts) {
                return true;
            }
        }
        if key.starts_with("fix(hold): ") {
            if !s.holds_read {
                return true;
            }
            if key.starts_with("fix(hold): ci-") {
                let merge = Ere::new(r"after cleanup merges? ([^ ]+) \(");
                let named = merge
                    .captures(raw)
                    .and_then(|g| g.get(1).copied().flatten())
                    .map(|(a, b)| &raw[a..b]);
                if !named.is_some_and(|n| self.slugs.contains(n)) {
                    return true;
                }
            }
        }
        false
    }
}

/// The row's `#of/` parent, when it has one.
fn parent_of(raw: &str) -> Option<&str> {
    let tag = Ere::new(r" #of/([^ ]+)");
    tag.captures(raw)
        .and_then(|g| g.get(1).copied().flatten())
        .map(|(a, b)| &raw[a..b])
}

/// The child row ids in notes' settle refusal, "<id> has N open child row(s) (<ids>); pass --children ...".
fn open_children(err: &str) -> Option<&str> {
    let refusal = Ere::new(r" open child row\(s\) \((.*)\); pass --children");
    refusal
        .captures(err)
        .and_then(|g| g.get(1).copied().flatten())
        .map(|(a, b)| &err[a..b])
}

/// Closes row `raw` (its id `id`) as recovered; whether it did. Open child rows filed under the red (a
/// fault its session found) are work of their own: they move up to the red's parent, and with no parent
/// the red stays open, said, until they close (ar-12800).
fn close(board: &str, scope: &str, id: &str, raw: &str, key: &str, t: i64) -> bool {
    let proof = format!("run:fleet-bench-triage-{}", fleet_base::clock::local_day(t));
    let mut args = vec!["ptask", board];
    if !scope.is_empty() {
        args.extend(["--owner", scope]);
    }
    args.extend(["done", id, "--proof", proof.as_str()]);
    let parent = parent_of(raw);
    if let Some(p) = parent {
        args.extend(["--children", p]);
    }
    let (rc, _, err) = upsert_run::call(&args, None);
    if rc == 0 {
        return true;
    }
    let err = err.trim_end_matches('\n');
    match open_children(err).filter(|_| parent.is_none()) {
        Some(kids) => say(
            WRITER,
            &format!("retire: {key} stays open until its child rows ({kids}) close, as it has no parent row to hand them to"),
        ),
        None if err.is_empty() => say(WRITER, &format!("retire: could not close {key}")),
        None => say(WRITER, &format!("retire: could not close {key}: {err}")),
    }
    false
}

/// The items of an alert's agent row `raw` that no run has started; none for another kind of row or a sheet's.
fn to_drop(s: &Snap, scope: &str, key: &str, raw: &str) -> Vec<String> {
    if scope.is_empty() || !key.starts_with(family::ALERT) {
        return Vec::new();
    }
    family::unstarted(&s.items, raw)
}

/// Drops each item of `slugs`, a cleared alert's that no run has started; whether all are gone. `--if queued` is
/// read under the queue's lock, so an item a run started meanwhile stays, and its row with it. Cancelled and not
/// closed ok: an ok close is a fix the red came back after, and two make it a loop.
fn drop_items(slugs: &[String], key: &str) -> bool {
    let why = format!("{key} cleared before the item started");
    slugs.iter().all(|slug| {
        let mut argv = match super::asks::cmd("TRIAGE_DROP_CMD") {
            Ok(a) => a,
            Err(e) => {
                say(WRITER, &e);
                return false;
            }
        };
        argv.extend(
            [
                slug.as_str(),
                "--as",
                "moot",
                "--if",
                "queued",
                "--why",
                why.as_str(),
            ]
            .map(str::to_string),
        );
        let gone = super::run(&argv, None, true).0 == 0;
        if !gone {
            say(
                WRITER,
                &format!(
                    "retire: {key} stays open: its item {slug} could not be dropped or has started"
                ),
            );
        }
        gone
    })
}

/// The row's own key when it is one of this writer's, and a kind that closes on recovery.
fn own_key(c: &Ctx, r: &Row) -> Option<String> {
    // a cause is a key's only when it reads back as itself: another fleet-bench cause of the same shape is not
    let key = Some(&r.origin)
        .filter(|o| *o == WRITER)
        .and_then(|_| reds::cause_key(&r.cause))
        .filter(|k| fleet_store::board_keys::key_cause(k).as_deref() == Some(r.cause.as_str()))?;
    r.id()?;
    // only these kinds close on recovery; a lesson row is retro's (src/triage/retro_run.rs retire)
    const KINDS: [&str; 7] = [
        "check(watch): ",
        "check(alert): ",
        "fix(hold): ",
        "fix(logs): ",
        "fix(unit): ",
        "fix(runner): ",
        "check(red): ",
    ];
    (KINDS.iter().any(|k| key.starts_with(k)) || c.routes.key_watch(&key).is_some()).then_some(key)
}

/// The row ids a key's recovery closes, and how many it closed (or would, dry).
pub(super) fn retire(c: &Ctx, s: &Snap) -> u32 {
    if !Path::new(c.watch_state).is_dir() {
        return 0;
    }
    if !s.board_read {
        say(
            WRITER,
            &format!("retire: {} agent board unreadable", c.board),
        );
        return 0;
    }
    if !s.items_read {
        return 0;
    }
    let t = s.t;
    let keys = match watch_keys(&s.watch) {
        Ok(k) => k,
        Err(e) => {
            say(WRITER, &e);
            return 0;
        }
    };
    let held = reds::alerts_held(&c.routes.watches, t, !c.dry).unwrap_or_else(|_| "*".to_string());
    let rd = Reads::new(c, s, keys, &held);
    let mut retired = 0;
    for (scope, r) in &s.board {
        let Some(key) = own_key(c, r) else {
            continue;
        };
        let Some(id) = r.id() else { continue };
        let watch = c.routes.key_watch(&key);
        let scope = if scope == "-" { "" } else { scope.as_str() };
        if rd.live.contains(&key) || group_live(s, &id, &rd.live) {
            continue;
        }
        // a watch row stays while red with no since, or until its watch reads OK past TRIAGE_CLEAR_HOLD
        if watch.is_some_and(|n| reds::watch_cleared_op(&n, t) != Ok(0)) {
            continue;
        }
        // A started sheet row is the human's (or a hand session's), which no queue item tracks: it stays.
        let raw = r.raw.as_str();
        let alert = key.starts_with(family::ALERT);
        let waiting = to_drop(s, scope, &key, raw);
        let started = !scope.is_empty() && raw.starts_with("- [/]");
        let open = raw.starts_with("- [ ]")
            || (started && (!waiting.is_empty() || !family::in_hand(&s.items, raw)));
        if !open || (alert && rd.all_held) || rd.kind_holds(s, &key, raw) {
            continue;
        }
        if c.dry {
            println!("retire: {key}");
            retired += 1;
        } else if drop_items(&waiting, &key) && close(c.board, scope, &id, raw, &key, t) {
            retired += 1;
        }
    }
    retired
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str, raw: &str) -> Row {
        Row {
            text: text.into(),
            raw: raw.into(),
            cause: String::new(),
            origin: String::new(),
        }
    }

    #[test]
    fn an_unreadable_watch_read_has_no_keys_so_no_row_retires() {
        assert_eq!(
            watch_keys(&Err("boom".into())),
            Err("retire: cannot read the watch keys".to_string())
        );
    }

    #[test]
    fn a_member_with_a_row_of_its_own_is_dropped() {
        let key = "check(watch): spend tripped";
        let c = fleet_store::board_keys::key_cause(key).unwrap();
        let mut own = row(key, "- [ ] x");
        own.cause = c;
        own.origin = WRITER.into();
        let board = vec![("agent".to_string(), own)];
        let members = format!("a1\t{key}\na2\tfix(unit): other\n");
        assert_eq!(members_unowned(&members, &board), "a2\tfix(unit): other\n");
    }

    #[test]
    fn a_runner_clears_on_a_verdict_that_is_not_failed_or_stalled() {
        let v = "alpha\tWORKED\nbeta\tFAILED\ngamma\tSTALLED\ndelta\t\n";
        assert!(runner_cleared("alpha", v));
        for n in ["beta", "gamma", "delta", "none"] {
            assert!(!runner_cleared(n, v), "{n}");
        }
    }

    #[test]
    fn group_live_reads_unknown_members_as_live() {
        let mut s = Snap::new(0);
        s.members = "r1\tcheck(unit): a\n".into();
        let live: HashSet<String> = ["check(unit): a".to_string()].into();
        assert!(group_live(&s, "r1", &live));
        assert!(!group_live(&s, "r2", &live));
        s.members_read = false;
        assert!(group_live(&s, "r2", &HashSet::new()));
    }

    #[test]
    fn a_recovered_logs_row_stays_while_the_log_is_unread_or_names_it() {
        let s = Snap::new(0);
        let none = Reads {
            live: HashSet::new(),
            all_held: false,
            recent: None,
            units_read: true,
            verdicts: String::new(),
            slugs: HashSet::new(),
        };
        assert!(none.kind_holds(&s, "fix(logs): r1 failed", ""));
        let seen = Reads {
            recent: Some(["runner r1".to_string(), "fix(logs): r1 failed".to_string()].into()),
            ..none
        };
        assert!(seen.kind_holds(&s, "fix(logs): r1 failed", ""));
        let gone = Reads {
            recent: Some(["runner r1".to_string()].into()),
            ..seen
        };
        assert!(!gone.kind_holds(&s, "fix(logs): r1 failed", ""));
    }

    #[test]
    fn unit_and_red_rows_stay_when_their_read_failed() {
        let mut s = Snap::new(0);
        s.red_read = false;
        let rd = Reads {
            live: HashSet::new(),
            all_held: false,
            recent: None,
            units_read: false,
            verdicts: String::new(),
            slugs: HashSet::new(),
        };
        assert!(rd.kind_holds(&s, "fix(unit): u.service failed", ""));
        assert!(rd.kind_holds(&s, "check(red): x", ""));
        s.red_read = true;
        assert!(!rd.kind_holds(&s, "check(red): x", ""));
    }

    #[test]
    fn a_row_hands_its_children_to_its_parent_and_reads_the_refusal() {
        assert_eq!(
            parent_of("- [ ] fix(unit): a failed #of/ar-1 <!-- id:ar-9 -->"),
            Some("ar-1")
        );
        assert_eq!(
            parent_of("- [ ] fix(unit): a failed <!-- id:ar-9 -->"),
            None
        );
        assert_eq!(
            open_children("ar-9 has 2 open child row(s) (ar-10, ar-11); pass --children <parent>"),
            Some("ar-10, ar-11")
        );
        assert_eq!(open_children("notes: no such row"), None);
    }

    #[test]
    fn a_runner_row_stays_until_its_verdict_clears() {
        let s = Snap::new(0);
        let mut rd = Reads {
            live: HashSet::new(),
            all_held: false,
            recent: None,
            units_read: true,
            verdicts: "r1\tFAILED\n".into(),
            slugs: HashSet::new(),
        };
        assert!(rd.kind_holds(&s, "fix(runner): r1 is failing", ""));
        rd.verdicts = "r1\tOK\n".into();
        assert!(!rd.kind_holds(&s, "fix(runner): r1 is failing", ""));
    }
}
