//! The queue holds only work that can start now (ar-10197), so a queued item held on something its
//! board row can carry goes back to that row with the gate. This is the one home of what a row can
//! carry: the reap step that returns those items, the starved branch that names one still queued,
//! and `fleet-bench pipeline --check held` all read `Queue`, so the watch counts only what the reap
//! moves (ar-10535), plus the `stranded` items no reap may move, which wait on a person (ar-11570).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! reap-held-rows          the reap step: each held item its row can stand in for returned to it, logged (settle.sh)
//! held-queued --cut EPOCH a line an item a reap step returns, or one held on its own row's dead gate with unmerged work, queued before EPOCH; nothing when the queue is unreadable (headroom.sh)

use super::op::{int, lines, Ops};
use super::{key_text, sys};
use crate::ask::sys::Ran;
use crate::clock;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// The hold of an item a pending ask holds, group 1 the ask's tag.
pub(super) const PENDING_ASK: &str = "^ask:([^ ]+) \\(pending\\)";

/// The hold of an item an agent-hold someone holds, as hold.rs resource_hold prints `agent-hold
/// check`: a pause such as a human's, or a desk a session claimed. Not a desk turn ("behind <slug>"),
/// which starts on the next release, nor a check that failed, which reads nothing.
const PAUSE: &str = "^hold:[A-Za-z0-9._-]+ \\(since ";

/// Whether the item's `after:` names the slug.
pub(super) fn follows(it: &Value, slug: &str) -> bool {
    key_text(it, "after").split([' ', ',']).any(|a| a == slug)
}

pub(super) const OPS: &Ops = &[
    ("reap-held-rows", &[], 0, |_| Ok(reap())),
    ("held-queued", &["--cut"], 0, |c| {
        lines(held_queued(int(c, "--cut")?))
    }),
];

/// The lines of the items of `Queue::held` that were already held at `cut` (the unreadable queue
/// lists none).
pub fn held_queued(cut: i64) -> Vec<String> {
    let items = json::values(&active().out);
    Queue::of(&items, clock::now()).overdue(cut)
}

/// The human's rule (plan pasted-content-id-65a2-ng-the-misty-pancake P4, 2026-12-17): an `at:` hold
/// this many hours out or less is work about to start and stays queued; one further out waits on its
/// row, gated `#at/`.
const AT_NEAR_H: i64 = 24; // mechanism: the human's rule of 2026-12-17, the edge of "about to start"

/// Every active item, brief: no rule here reads an item's task.
fn active() -> Ran {
    sys::queue_read(&["list", "--json", "--brief", "--state", "active"])
}

fn has(it: &Value, keys: &[&str]) -> bool {
    keys.iter().any(|k| !key_text(it, k).is_empty())
}

fn has_pr(it: &Value) -> bool {
    has(it, &["pr", "open_pr"])
}

/// Unmerged work, which a return would not carry to the row: a pushed branch or a salvage pointer.
fn has_work(it: &Value) -> bool {
    has(it, &["branch", "salvage"])
}

/// Whether the hold is a gate that never clears on the item's own row (`row`, empty for none).
fn dead_own_gate(row: &str, hold: &str) -> bool {
    let own = row.rsplit(':').next().unwrap_or("");
    !own.is_empty()
        && hold.starts_with(&format!("takes {own}, whose gate #"))
        && hold.contains(" never clears: ")
}

/// A queued item a board row can stand in for: it has a row, no PR and no unmerged work of its own
/// (a return would strand them), no red, validate or shaping tag (their own paths settle them,
/// ar-10196) and no `from: item:`, since a step or a lander another item filed carries fields a row
/// cannot, and its `at:` is a deploy's own wait.
fn row_kind(it: &Value) -> bool {
    has(it, &["row"])
        && !has_pr(it)
        && !has_work(it)
        && !key_text(it, "from").starts_with("item:")
        && !key_text(it, "tags")
            .split(' ')
            .any(|t| matches!(t, "red" | "validate" | "shaping"))
}

/// The active items and what they say of each other.
pub struct Queue<'a> {
    queued: Vec<&'a Value>,
    /// The slugs with a row and no PR, so an `#after/` gate on the row can stand in for the item.
    gates: HashSet<String>,
    /// How many items name each row. A return un-starts the row with no owner check, so an item
    /// whose row another live item works (an ask-resume item on its asker's row) is never returned.
    named: HashMap<String, usize>,
    /// The last minute an `at:` hold is near, as the hold prints it.
    near: String,
    after: Ere,
    at: Ere,
    takes: Ere,
    rbw: Ere,
    pause: Ere,
    ask: Ere,
}

impl<'a> Queue<'a> {
    pub fn of(active: &'a [Value], now: i64) -> Queue<'a> {
        let mut named = HashMap::new();
        for row in active.iter().map(|it| key_text(it, "row")) {
            *named.entry(row).or_insert(0) += 1;
        }
        Queue {
            queued: active
                .iter()
                .filter(|it| it.at("state").as_str() == Some("queued"))
                .collect(),
            gates: active
                .iter()
                .filter(|it| has(it, &["row"]) && !has_pr(it))
                .map(|it| key_text(it, "slug"))
                .collect(),
            named,
            near: clock::local_minute(now + AT_NEAR_H * 3600),
            after: Ere::new("^after ([A-Za-z0-9._-]+( [A-Za-z0-9._-]+)*)$"),
            at: Ere::new("^at[: ]([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2})$"),
            takes: Ere::new("^takes [^ ,]+, whose gate #[^ ]+ waits: (.+)$"),
            rbw: Ere::new("^rbw[: ][^ ]+ \\(not in rbw yet\\)$"),
            pause: Ere::new(PAUSE),
            ask: Ere::new(PENDING_ASK),
        }
    }

    /// The slugs of an `after <slugs>` hold.
    fn deps(&self, hold: &str) -> Option<Vec<String>> {
        let slugs = self.after.is_match(hold).then(|| self.after.group(hold, 1));
        slugs.map(|s| s.split(' ').map(str::to_string).collect())
    }

    /// Why the item's row can carry its hold, None when it cannot:
    /// - after items that are each live with a row and no PR: the row waits gated `#after/<their
    ///   rows>`. One after an item with a PR stays queued: as a plan phase its gate would read clear
    ///   stacked, promote would queue it and the next pass return it again;
    /// - an `at:` more than AT_NEAR_H out;
    /// - a gate a row already carries (hold.rs taken_wait), unless it is one that would keep the item
    ///   queued as its own tag (row_gate). One that `never clears` counts only on
    ///   the item's own row, where the board's dead-gate steps reach it once no item names the row;
    ///   on another row it needs a person, as an unreadable gate does;
    /// - an rbw entry the human has not added. A listing that could not be read is no such hold, so a
    ///   locked rbw moves nothing;
    /// - an agent-hold someone holds (PAUSE): the return writes `#hold/<res>` on the row, and the
    ///   board queues it again once the hold lifts.
    fn returnable(&self, it: &Value) -> Option<String> {
        let row = key_text(it, "row");
        if !row_kind(it) || self.named.get(&row).is_some_and(|n| *n > 1) {
            return None;
        }
        let hold = key_text(it, "hold");
        if let Some(deps) = self.deps(&hold) {
            let gated = deps.iter().all(|d| self.gates.contains(d));
            return gated.then(|| format!("waits after {}", deps.join(" ")));
        }
        // local minutes both, so string order is time order
        let at = self.at.group(&hold, 1);
        if at > self.near {
            return Some(format!("held until {at}"));
        }
        let dead = dead_own_gate(&row, &hold);
        let gate = self.row_gate(&hold) || self.rbw.is_match(&hold) || self.pause.is_match(&hold);
        (dead || gate).then_some(hold)
    }

    /// Held on its own row's gate that never clears with a branch or salvage and no PR: no reap step
    /// returns it, since a return strands that work (has_work), and the board's dead-gate steps never
    /// reach the row while it names it, so it waits on a person (ar-11570).
    fn stranded(&self, it: &Value) -> bool {
        has_work(it) && !has_pr(it) && dead_own_gate(&key_text(it, "row"), &key_text(it, "hold"))
    }

    /// Whether the hold is a row's waiting gate that lasts: not an `at` within AT_NEAR_H, nor an rbw
    /// listing that could not be read. The gate reads as its queue tag's hold, a space for its colon.
    fn row_gate(&self, hold: &str) -> bool {
        let gate = self.takes.group(hold, 1);
        let at = self.at.group(&gate, 1);
        let unread = gate.starts_with("rbw ") && !self.rbw.is_match(&gate);
        !gate.is_empty() && !unread && (at.is_empty() || at > self.near)
    }

    /// Whether a queued item outside `with` waits after `slug`: a return takes an item's queued
    /// followers along, so it would move that one too.
    fn followed(&self, slug: &str, with: &HashSet<String>) -> bool {
        self.queued
            .iter()
            .any(|q| !with.contains(&key_text(q, "slug")) && follows(q, slug))
    }

    /// Each item the reap step returns with why: the returnable ones no item outside them follows.
    fn returned(&self) -> Vec<(&'a Value, String)> {
        let mut kept: Vec<(&Value, String)> = self
            .queued
            .iter()
            .filter_map(|it| Some((*it, self.returnable(it)?)))
            .collect();
        loop {
            let with: HashSet<String> = kept.iter().map(|(it, _)| key_text(it, "slug")).collect();
            let before = kept.len();
            kept.retain(|(it, _)| !self.followed(&key_text(it, "slug"), &with));
            if kept.len() == before {
                return kept;
            }
        }
    }

    /// The slug and why of each item to return: a chain's roots only, since a return takes the
    /// queued items after it, each gated `#after/` on the one before.
    fn roots(&self) -> Vec<(String, String)> {
        let all = self.returned();
        let slugs: HashSet<String> = all.iter().map(|(it, _)| key_text(it, "slug")).collect();
        let root = |it: &Value| {
            let deps = self.deps(&key_text(it, "hold")).unwrap_or_default();
            !deps.iter().any(|d| slugs.contains(d))
        };
        all.into_iter()
            .filter(|(it, _)| root(it))
            .map(|(it, why)| (key_text(it, "slug"), why))
            .collect()
    }

    /// Held on a pending ask its row can carry, which `reap_ask_held` returns. Any other item waits
    /// queued on its ask by design (settle_item, ar-10131).
    fn ask_carried(&self, it: &Value) -> bool {
        self.ask.is_match(&key_text(it, "hold"))
            && (has(it, &["row"]) || key_text(it, "from").starts_with("board:"))
            && !has_pr(it)
            && !has_work(it)
            && !self.followed(&key_text(it, "slug"), &HashSet::new())
    }

    /// Every queued item a reap step returns to its row, then each `stranded` one, which none does.
    pub fn held(&self) -> Vec<&'a Value> {
        let asks = self.queued.iter().filter(|it| self.ask_carried(it));
        let stranded = self.queued.iter().filter(|it| self.stranded(it));
        let returned = self.returned().into_iter().map(|(it, _)| it);
        returned
            .chain(asks.copied())
            .chain(stranded.copied())
            .collect()
    }

    /// A line an item of `held` queued before `cut`: a reap step that failed (its log says why), a
    /// path that queued a held item, or a `stranded` one, whose line says it needs a person. Any other
    /// hold no reap step moves is none, since nothing would clear it.
    fn overdue(&self, cut: i64) -> Vec<String> {
        let since = |it: &Value| {
            ["queued", "requeued"]
                .iter()
                .filter_map(|k| clock::from_utc_iso(it.at(k).as_str()?).ok())
                .max()
        };
        let line = |it: &Value| {
            let at = match key_text(it, "requeued") {
                at if at.is_empty() => key_text(it, "queued"),
                at => at,
            };
            let slug = key_text(it, "slug");
            if self.stranded(it) {
                format!("{slug} ({}, queued {at}): it has unmerged work (branch or salvage), so no reap returns it; a person lands, drops or ungates it", why(it))
            } else {
                format!("{slug} ({}, queued {at})", why(it))
            }
        };
        let held = self.held().into_iter();
        held.filter(|it| since(it).is_some_and(|t| t < cut))
            .map(line)
            .collect()
    }
}

/// What holds an item of `Queue::held`.
pub fn why(it: &Value) -> String {
    match key_text(it, "hold") {
        hold if hold.is_empty() => {
            let outside = key_text(it, "outside_hold");
            outside.split(',').next().unwrap_or("").to_string()
        }
        hold => hold,
    }
}

/// The reap step. A return the queue refused is logged once while its last line stays the same,
/// kept in `held-rows-failed/<slug>`.
fn reap() -> i32 {
    let read = active();
    if !read.ok() {
        let why = sys::last_line(&read);
        sys::logline(&format!("reap: held queue items were not read: {why}"));
        return 0;
    }
    let items = json::values(&read.out);
    for (slug, why) in Queue::of(&items, clock::now()).roots() {
        let stamp = sys::dir().join("held-rows-failed").join(&slug);
        let back =
            format!("held in the queue ({why}): it waits on its board row, which carries its gate");
        let ran = sys::queue(&["return", &slug, "--why", &back])
            .env("AQ_RETURN_QUEUED", "1")
            .run_both();
        let out = ran.out.trim_end_matches('\n');
        let last = out.rsplit('\n').next().unwrap_or("");
        let said = if ran.rc == 0 {
            let more = match out {
                "" => String::new(),
                _ => format!(": {}", out.replace('\n', "; ")),
            };
            format!("returned to its board row ({why}){more}")
        } else if sys::item_state(&slug) == "done" {
            // The item closed, but its row was left started or ungated.
            format!("returned, but its board row did not finish the move: {last}")
        } else {
            let told = std::fs::read_to_string(&stamp).unwrap_or_default();
            if told.trim_end_matches('\n') == last {
                continue;
            }
            let kept = stamp.parent().map_or(Ok(()), std::fs::create_dir_all);
            if let Err(e) = kept.and_then(|()| std::fs::write(&stamp, format!("{last}\n"))) {
                sys::logline(&format!("reap: {} not written: {e}", stamp.display()));
            }
            sys::logline(&format!(
                "reap: held item {slug} stays queued: agent-queue return failed: {last}"
            ));
            continue;
        };
        let _ = std::fs::remove_file(&stamp); // only a failure leaves one
        sys::logline(&format!("reap: held item {slug} {said}"));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(slug: &str, hold: &str, more: &str) -> Value {
        let mut v = json::parse(&format!(
            r#"{{"slug":"{slug}","state":"queued","row":"ar:{slug}","tags":"needs:cluster","from":"auto:plans","queued":"2026-12-01T10:00:00Z"}}"#
        ))
        .unwrap();
        v.put("hold", Value::Str(hold.into()));
        if let Some(Value::Obj(more)) = json::parse(more) {
            for (k, x) in more {
                v.put(&k, x);
            }
        }
        v
    }

    fn roots(items: &[Value]) -> Vec<String> {
        let roots = Queue::of(items, 0).roots();
        roots.into_iter().map(|(slug, _)| slug).collect()
    }

    fn held(items: &[Value]) -> Vec<String> {
        let held = Queue::of(items, 0).held();
        held.into_iter().map(|it| key_text(it, "slug")).collect()
    }

    /// The hold strings are the ones agent-queue prints (hold.rs taken_wait, rbw_pending). A held item
    /// two writers left in queued/ after its add, `takes` and `rbw`, is ar-10554.
    #[test]
    fn a_waiting_gate_an_rbw_entry_not_added_and_its_own_rows_dead_gate_return_an_item() {
        let takes = "takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)";
        let new = "rbw:infra/k (not in rbw yet)";
        let own =
            "takes ar-8, whose gate #after/ar-9 never clears: after ar-9: that row was dropped";
        let items = [
            it("takes", takes, "{}"),
            it("rbw", new, "{}"),
            it("ar-8", own, "{}"),
            // none of these: a dead gate on another row, a gate or a listing nothing could read, no
            // row, its own PR, branch or salvage, a red, a step another item filed, a shared row
            it("dead", &own.replace("ar-8", "ar-3"), "{}"),
            it(
                "unread",
                "takes ar-5, whose gates cannot be read (notes board --json failed)",
                "{}",
            ),
            it("locked", "rbw:infra/k (rbw locked or missing)", "{}"),
            it(
                "rowlocked",
                "takes ar-6, whose gate #rbw/infra/k waits: rbw infra/k (rbw locked or missing)",
                "{}",
            ),
            it("norow", takes, r#"{"row":""}"#),
            it("owned", new, r##"{"open_pr":"o/r#4"}"##),
            it("branched", new, r#"{"branch":"b"}"#),
            it("salvaged", new, r#"{"salvage":"s"}"#),
            it("red", new, r#"{"tags":"x red"}"#),
            it("step", new, r#"{"from":"item:a"}"#),
            it("shared", new, r#"{"row":"ar:sh"}"#),
            it("sharer", "", r#"{"row":"ar:sh"}"#),
        ];
        assert_eq!(roots(&items), ["takes", "rbw", "ar-8"]);
        assert_eq!(held(&items), ["takes", "rbw", "ar-8"]);
    }

    /// Unmerged work on its own row's dead gate is named but never returned (ar-11570).
    #[test]
    fn a_branch_or_salvage_on_its_own_rows_dead_gate_is_held_but_never_returned() {
        let own = |slug: &str| {
            format!("takes {slug}, whose gate #after/ar-9 never clears: after ar-9: that row was dropped")
        };
        let items = [
            it("ar-1", &own("ar-1"), r#"{"branch":"b"}"#),
            it("ar-2", &own("ar-2"), r#"{"salvage":"s"}"#),
            // none of these: a dead gate on another row, its own PR, a waiting gate, no row
            it("ar-3", &own("ar-7"), r#"{"branch":"b"}"#),
            it(
                "ar-4",
                &own("ar-4"),
                r##"{"branch":"b","open_pr":"o/r#4"}"##,
            ),
            it(
                "ar-5",
                "takes ar-5, whose gate #after/ar-2 waits: after ar-2 (open)",
                r#"{"branch":"b"}"#,
            ),
            it("ar-6", &own(""), r#"{"row":"","branch":"b"}"#),
        ];
        assert!(roots(&items).is_empty());
        assert_eq!(held(&items), ["ar-1", "ar-2"]);
        let cut = clock::from_utc_iso("2026-12-02T10:00:00Z").unwrap();
        let lines = Queue::of(&items, 0).overdue(cut);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with(&format!(
            "ar-1 ({}, queued 2026-12-01T10:00:00Z): it has unmerged work",
            own("ar-1")
        )));
        assert!(lines[1].contains("a person lands, drops or ungates it"));
    }

    /// ar-11989: 20 items sat queued on hold:ar-8003-rewrites, the human's pause, that no reap read.
    #[test]
    fn a_held_agent_hold_returns_an_item_and_a_desk_turn_or_a_failed_check_does_not() {
        let pause =
            "hold:ar-8003-rewrites (since 2026-12-28T15:54:28-0800 by hub/dotfiles:1: paused)";
        let items = [
            it("paused", pause, "{}"),
            // none of these: a desk turn, a failed check, its own PR, a branch, no row
            it("turn", "hold:mac-desktop (behind ar-2, auth)", "{}"),
            it("starting", "hold:mac-desktop (behind ar-2, starting)", "{}"),
            it(
                "away",
                "hold:mac-desktop (desk:auth waits for the human, away)",
                "{}",
            ),
            it("unread", "hold:x (agent-hold check failed, exit 2)", "{}"),
            it("owned", pause, r##"{"open_pr":"o/r#4"}"##),
            it("branched", pause, r#"{"branch":"b"}"#),
            it("norow", pause, r#"{"row":""}"#),
        ];
        assert_eq!(roots(&items), ["paused"]);
        assert_eq!(held(&items), ["paused"]);
        assert_eq!(Queue::of(&items, 0).roots()[0].1, pause);
    }

    #[test]
    fn a_chain_returns_from_its_root_and_an_item_followed_from_outside_stays() {
        let chain = |last: &str| {
            [
                it("base", "", "{}"),
                it("a", "after base", r#"{"after":"base"}"#),
                it("b", "after a", r#"{"after":"a"}"#),
                it("c", "after b", last),
            ]
        };
        let whole = chain(r#"{"after":"b"}"#);
        assert_eq!(roots(&whole), ["a"]);
        assert_eq!(held(&whole), ["a", "b", "c"]);
        // c has a PR, so it cannot go, and neither can what it waits after
        assert!(held(&chain(r##"{"after":"b","open_pr":"o/r#1"}"##)).is_empty());
        // stacked after an item with a PR
        let stacked = [
            it("base", "", r##"{"open_pr":"o/r#1"}"##),
            it("a", "after base", r#"{"after":"base"}"#),
        ];
        assert!(held(&stacked).is_empty());
    }

    #[test]
    fn an_at_hold_returns_only_past_the_near_hours() {
        let at = |secs: i64| format!("at:{}", clock::local_minute(AT_NEAR_H * 3600 + secs));
        assert!(held(&[it("near", &at(0), "{}")]).is_empty());
        let far = [it("far", &at(60), "{}")];
        // The same edge for an #at/ gate on the item's row (ar-11125).
        let row = |secs: i64| {
            let at = at(secs).replacen(':', " ", 1);
            format!("takes ar-1, whose gate #at/x waits: {at}")
        };
        assert!(held(&[it("near", &row(0), "{}")]).is_empty());
        assert_eq!(held(&[it("far", &row(60), "{}")]), ["far"]);
        let why = format!("held until {}", &at(60)[3..]);
        assert_eq!(Queue::of(&far, 0).roots(), [("far".to_string(), why)]);
    }

    #[test]
    fn a_pending_ask_is_held_only_where_the_row_can_carry_it() {
        let ask = "ask:k=a+b (pending)";
        let items = [
            it("asked", ask, "{}"),
            it("board", ask, r#"{"row":"","from":"board:game:x"}"#),
            it("norow", ask, r#"{"row":""}"#),
            it("owned", ask, r##"{"pr":"o/r#1"}"##),
            it("branched", ask, r#"{"branch":"b"}"#),
            it("led", ask, "{}"),
            it("next", "after led", r#"{"after":"led","open_pr":"o/r#2"}"#),
        ];
        assert_eq!(held(&items), ["asked", "board"]);
        assert!(roots(&items).is_empty());
    }

    #[test]
    fn a_held_item_is_overdue_by_its_last_queueing() {
        let hold = "rbw:infra/k (not in rbw yet)";
        let requeued = r#"{"requeued":"2026-12-02T10:00:00Z"}"#;
        let items = [it("old", hold, "{}"), it("again", hold, requeued)];
        let cut = clock::from_utc_iso("2026-12-02T10:00:00Z").unwrap();
        let q = Queue::of(&items, 0);
        assert_eq!(
            q.overdue(cut),
            [format!("old ({hold}, queued 2026-12-01T10:00:00Z)")]
        );
        assert_eq!(q.overdue(cut + 1).len(), 2);
    }

    #[test]
    fn an_item_with_no_hold_names_its_first_outside_one() {
        let v = it("a", "", r#"{"outside_hold":"ask:k (pending), at:x"}"#);
        assert_eq!(why(&v), "ask:k (pending)");
    }
}
