//! The queue holds only work that can start now (ar-10197), so a queued item held on something its
//! board row can carry goes back to that row with the gate. This is the one home of what a row can
//! carry: the reap step that returns those items, the starved branch that names one still queued,
//! and `fleet-bench pipeline --check held` all read `Queue`. The watch counts every queued item with a
//! hold, so an exception in what the reap moves reads as red, not clean (ar-12145); it lets be a wait the
//! queue is the one home of by its writer's contract (Queue::queue_home, ar-13003). An item with a
//! PR, a pushed branch, a salvage or a command goes back too: the row's next promote reopens that
//! item with its work instead of filing a new one (reopen_promoted, ar-11992); a job with no row
//! gets one filed, gated on its date.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! reap-held-rows          the reap step: each held item its row can stand in for returned to it, logged (settle.sh)
//! held-queued --cut EPOCH a line per queued item held, queued before EPOCH; nothing when the queue is unreadable

use super::locks::{hold_files, FILE_HOLD};
use super::op::{int, lines, Ops};
use super::{key_text, sys};
use crate::ask::sys::Ran;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use fleet_store::queue::gatetag::{self, Gate};
use fleet_store::queue::{hold, humanwork, writers};
use std::collections::{HashMap, HashSet};

/// The hold of an item a pending ask holds, group 1 the ask's tag.
pub(super) const PENDING_ASK: &str = "^(ask[:/][^ ]+) \\(pending\\)";

/// The hold of an item an agent-hold someone holds, as hold.rs resource_hold prints `agent-hold
/// check`: a pause such as a human's, or a desk a session claimed. Not a desk turn ("behind <slug>"),
/// which starts on the next release, nor a check that failed, which reads nothing.
const PAUSE: &str = "^hold[:/][A-Za-z0-9._-]+ \\(since ";

/// The hold of an item a pr gate holds on a PR still open, as hold.rs tag_hold prints it (in either
/// spelling, `pr/o/r/N` or `pr:o/r#N`): the row carries it as `#pr/`. Not a validate's "which <slug> reviewed", nor a PR closed unmerged.
const OPEN_PR: &str = "^pr(:[^ ]+#|/[^ ]+/)[0-9]+ not merged$";

/// The hold of a land step on the PR its pair's validate reviewed, as hold.rs after_hold prints it: the
/// add queues it held by design (addsteps admit `queue_holds`) and that PR's merge releases it.
const REVIEWED_PR: &str = "^pr(:[^ ]+#|/[^ ]+/)[0-9]+ not merged, which [^ ]+ reviewed$";

/// Whether a hold never clears by itself (hold.rs after_hold `never releases`, taken_wait `never
/// clears`): it needs a person, wherever the item waits.
fn dead(hold: &str) -> bool {
    hold.contains(" never releases") || hold.contains(" never clears")
}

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
    let items = hold_files(json::values(&active_whole().out));
    Queue::of(&items).overdue(cut)
}

/// Every active item with its task, which names the files it waits on (locks::hold_files).
fn active_whole() -> Ran {
    sys::queue_read(&["list", "--json", "--state", "active"])
}

/// Every active item, brief: no rule of a follower reads an item's task.
pub(super) fn active() -> Ran {
    sys::queue_read(&["list", "--json", "--brief", "--state", "active"])
}

fn has(it: &Value, keys: &[&str]) -> bool {
    keys.iter().any(|k| !key_text(it, k).is_empty())
}

/// Whether a `pr:` hold names one of the item's own PRs: the return drops that gate (writers.rs
/// tag_gate, ar-4042), so its row would start at once and the item come straight back.
fn own_pr_hold(it: &Value, hold: &str) -> bool {
    let tag = match hold.split(' ').next().and_then(Gate::parse) {
        Some(Gate::Pr(r)) => Some(r),
        _ => None,
    };
    let own = |r: &str| {
        ["pr", "open_pr"].iter().any(|k| {
            key_text(it, k)
                .split([' ', ','])
                .any(|o| o.eq_ignore_ascii_case(r))
        })
    };
    tag.is_some_and(|r| own(&r))
}

/// Whether the hold is a gate that never clears on the item's own row (`row`, empty for none).
fn dead_own_gate(row: &str, hold: &str) -> bool {
    let own = row.rsplit(':').next().unwrap_or("");
    !own.is_empty()
        && hold.starts_with(&format!("takes {own}, whose gate #"))
        && hold.contains(" never clears: ")
}

/// Whether a pending ask's item has a board row its return goes back to: its own, the one it came
/// from, or the new one the return behind that ask files (hold::files_row_kind, ar-12008) on a project
/// `boarded` names. Any other waits queued on the ask (askhome queue_on_ask).
pub(super) fn row_home(it: &Value, boarded: &dyn Fn(&str) -> bool) -> bool {
    let from = key_text(it, "from");
    has(it, &["row"])
        || from.starts_with("board:")
        || (hold::files_row_kind(&from, true) && boarded(&key_text(it, "project")))
}

/// Whether a project's rows go on a lab sheet, read from the project map once per call of `boards`.
pub(super) fn boards() -> impl Fn(&str) -> bool {
    let reg = project_map::Registry::from_path(&sys::map_path());
    move |p| reg.as_ref().is_some_and(|r| humanwork::boarded(r, p))
}

/// A queued item a board row can stand in for: not a validate item, which has no row and waits on its
/// author in the queue (queue_home). A shaping one goes back behind its gate as setlink.rs drops_shaping
/// tells its session to, and its row's promote shapes it once the gate clears (ar-12084). A red goes back
/// too: no red path clears a gate, so a red gated on another PR sat queued and tripped the check (ar-11963
/// on pr 6928, ar-12801). A return closes it cancelled, which fleet-bench reds reads as cancelled, never a
/// close ok, so it adds no came-back count. Its PR, branch or salvage, and the fields an item filed by
/// another item carries (`run` included), stay on the returned item, which the row's promote reopens.
fn may_stand_in(it: &Value) -> bool {
    !is_review(it)
}

/// Whether the item is a validate item.
fn is_review(it: &Value) -> bool {
    key_text(it, "tags").split(' ').any(|t| t == "validate")
}

/// The active items and what they say of each other.
pub struct Queue<'a> {
    queued: Vec<&'a Value>,
    /// Every active slug: an `after:` on an id none has is a board row's (writers.rs after_gates).
    live: HashSet<String>,
    /// The active validate items' slugs.
    reviews: HashSet<String>,
    /// How many items name each row. A return un-starts the row with no owner check, so an item
    /// whose row another live item works (an ask-resume item on its asker's row) is never returned.
    named: HashMap<String, usize>,
    after: Ere,
    at: Ere,
    takes: Ere,
    rbw: Ere,
    pause: Ere,
    pr: Ere,
    reviewed: Ere,
    file: Ere,
    /// The projects of the queued items whose rows go on a lab sheet (row_home).
    boarded: HashSet<String>,
}

impl<'a> Queue<'a> {
    pub fn of(active: &'a [Value]) -> Queue<'a> {
        Self::with(active, &boards())
    }

    /// `of`, with `boarded` saying which projects have a lab sheet.
    fn with(active: &'a [Value], boarded: &dyn Fn(&str) -> bool) -> Queue<'a> {
        let mut named = HashMap::new();
        for row in active.iter().map(|it| key_text(it, "row")) {
            *named.entry(row).or_insert(0) += 1;
        }
        Queue {
            queued: active
                .iter()
                .filter(|it| it.at("state").as_str() == Some("queued"))
                .collect(),
            live: active.iter().map(|it| key_text(it, "slug")).collect(),
            reviews: active
                .iter()
                .filter(|it| is_review(it))
                .map(|it| key_text(it, "slug"))
                .collect(),
            named,
            after: Ere::new("^after ([A-Za-z0-9._-]+( [A-Za-z0-9._-]+)*)$"),
            at: Ere::new("^at[: ]([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2})$"),
            takes: Ere::new("^takes [^ ,]+, whose gate #[^ ]+ waits: (.+)$"),
            rbw: Ere::new("^rbw[:/ ][^ ]+ \\(not in rbw yet\\)$"),
            pause: Ere::new(PAUSE),
            pr: Ere::new(OPEN_PR),
            reviewed: Ere::new(REVIEWED_PR),
            file: Ere::new(FILE_HOLD),
            boarded: active
                .iter()
                .map(|it| key_text(it, "project"))
                .filter(|p| boarded(p))
                .collect(),
        }
    }

    /// The slugs of an `after <slugs>` hold.
    fn deps(&self, hold: &str) -> Option<Vec<String>> {
        let slugs = self.after.is_match(hold).then(|| self.after.group(hold, 1));
        slugs.map(|s| s.split(' ').map(str::to_string).collect())
    }

    /// Why the item's row can carry its hold, None when it cannot:
    /// - after items that are each live, or open board rows no item has (row_after): the row waits gated
    ///   `#after/<their rows>`, or `#after/<slug>` for a leader with no row, which stays pending while
    ///   that row or item is open, whatever PR it has (gate.rs after_line, ar-10426, ar-12084). Not a
    ///   wait the queue is the home of (queue_home);
    /// - an `at:` still to come, however near: the row starts at its minute as the item would;
    /// - a gate a row already carries (hold.rs taken_wait), unless it is one that would keep the item
    ///   queued as its own tag (row_gate). One that `never clears` counts only on
    ///   the item's own row, where the board's dead-gate steps reach it once no item names the row;
    ///   on another row it needs a person, as an unreadable gate does;
    /// - an rbw entry the human has not added. A listing that could not be read is no such hold, so a
    ///   locked rbw moves nothing;
    /// - an agent-hold someone holds (PAUSE): the return writes `#hold/<res>` on the row, and the
    ///   board queues it again once the hold lifts;
    /// - a `pr:` tag on a PR still open (OPEN_PR) that is not its own (own_pr_hold): the row waits
    ///   gated `#pr/`;
    /// - a file another item changes (FILE_HOLD). The row carries no gate for it: its promote reads the
    ///   same lock (promote.rs past_files), so it starts once the holder merges, closes or is dropped.
    fn returnable(&self, it: &Value) -> Option<String> {
        let row = key_text(it, "row");
        let hold = key_text(it, "hold");
        if !self.carriable(it) || self.queue_home(it, &hold) {
            return None;
        }
        if let Some(deps) = self.deps(&hold) {
            let gated = deps.iter().all(|d| self.row_after(d));
            return gated.then(|| format!("waits after {}", deps.join(" ")));
        }
        let at = match Gate::parse(&hold) {
            Some(Gate::Moment(m)) => m,
            _ => self.at.group(&hold, 1),
        };
        if !at.is_empty() {
            return Some(format!("held until {at}"));
        }
        let dead = dead_own_gate(&row, &hold);
        let gate = self.row_gate(&hold)
            || self.rbw.is_match(&hold)
            || self.pause.is_match(&hold)
            || self.file.is_match(&hold)
            || (self.pr.is_match(&hold) && !own_pr_hold(it, &hold));
        (dead || gate).then_some(hold)
    }

    /// Whether an `after:` on `dep` is one a row can wait on: a live item, or a board row's id no active
    /// item has, which the return writes as that row's own gate (writers.rs after_gates; hold.rs
    /// after_status reads it pending while the row is open, ar-10810).
    fn row_after(&self, dep: &str) -> bool {
        self.live.contains(dep) || writers::row_shaped(dep)
    }

    /// Whether every queued item a return of `slug` takes along (each `after:` it, transitively) may go
    /// back to its own row (carriable) with every wait it has on that chain, so none is left dead behind
    /// it (ar-8774), none gets a new row, none's row is un-started under another item, and none loses a
    /// wait on an item outside it (ar-12003: ar-10968 sat on its ask while a phase with its own row
    /// waited after it alone).
    pub(super) fn followers_carried(&self, slug: &str) -> bool {
        let mut chain: HashSet<String> = HashSet::from([slug.to_string()]);
        let mut taken: Vec<&Value> = Vec::new();
        loop {
            let next: Vec<&Value> = self
                .queued
                .iter()
                .copied()
                .filter(|q| !chain.contains(&key_text(q, "slug")))
                .filter(|q| chain.iter().any(|s| follows(q, s)))
                .collect();
            if next.is_empty() {
                break;
            }
            chain.extend(next.iter().map(|q| key_text(q, "slug")));
            taken.extend(next);
        }
        taken.iter().all(|q| {
            let after = key_text(q, "after");
            let mut deps = after.split([' ', ',']).filter(|d| !d.is_empty());
            self.carriable(q) && deps.all(|d| chain.contains(d))
        })
    }

    /// Whether a return may send the item to a row: may_stand_in, and either its own row no other live
    /// item names, or, for an item with none, the new row the return files it (row_filed).
    fn carriable(&self, it: &Value) -> bool {
        let row = key_text(it, "row");
        let home = if row.is_empty() {
            self.row_filed(it)
        } else {
            self.named.get(&row).is_none_or(|n| *n <= 1)
        };
        may_stand_in(it) && home
    }

    /// An item with no row whose return files it one, by the return's own rule (humanwork
    /// return_files_row: hold::files_row_kind, on a project with a lab sheet): an ask's follow-up, a
    /// hand add, an adopted PR. A job (a deploy step, a check) also needs its `run`, since a row cannot carry its
    /// command: the promote reopens the same job with it (owners::carries_work).
    fn row_filed(&self, it: &Value) -> bool {
        (key_text(it, "mode") != "job" || has(it, &["run"]))
            && hold::files_row_kind(&key_text(it, "from"), false)
            && self.boarded.contains(&key_text(it, "project"))
    }

    /// A queued item outside `with` that waits after items all in it: the return of those takes it
    /// along, gated `#after/` on their rows (returnchain), so it never keeps them queued.
    fn carried(&self, with: &HashSet<String>) -> Option<(&'a Value, String)> {
        self.queued.iter().copied().find_map(|q| {
            let deps = self.deps(&key_text(q, "hold"))?;
            let along = !with.contains(&key_text(q, "slug"))
                && self.carriable(q)
                && deps.iter().all(|d| with.contains(d));
            along.then(|| (q, format!("waits after {}", deps.join(" "))))
        })
    }

    /// Whether the hold is a row's waiting gate, not an rbw listing that could not be read. The gate reads as its queue tag's hold, a space for its colon.
    fn row_gate(&self, hold: &str) -> bool {
        let gate = self.takes.group(hold, 1);
        let unread = gate.starts_with("rbw ") && !self.rbw.is_match(&gate);
        !gate.is_empty() && !unread
    }

    /// Whether a queued item outside `with` waits after `slug`: a return takes an item's queued
    /// followers along, so it would move that one too.
    fn followed(&self, slug: &str, with: &HashSet<String>) -> bool {
        self.queued
            .iter()
            .any(|q| !with.contains(&key_text(q, "slug")) && follows(q, slug))
    }

    /// Each item the reap step returns with why: the returnable ones and the followers their return
    /// carries (carried), less any an item outside them follows, and any carried one whose leader that
    /// drops (ar-12003: a paused phase stayed queued while the next phase waited after it).
    fn returned(&self) -> Vec<(&'a Value, String)> {
        let slugs = |kept: &[(&Value, String)]| -> HashSet<String> {
            kept.iter().map(|(it, _)| key_text(it, "slug")).collect()
        };
        let mut kept: Vec<(&Value, String)> = self
            .queued
            .iter()
            .filter_map(|it| Some((*it, self.returnable(it)?)))
            .collect();
        let own: HashSet<String> = slugs(&kept);
        while let Some(more) = self.carried(&slugs(&kept)) {
            kept.push(more);
        }
        loop {
            let with = slugs(&kept);
            let before = kept.len();
            kept.retain(|(it, _)| {
                let slug = key_text(it, "slug");
                let led = own.contains(&slug)
                    || self
                        .deps(&key_text(it, "hold"))
                        .is_some_and(|d| d.iter().all(|d| with.contains(d)));
                led && !self.followed(&slug, &with)
            });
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

    /// Held on a pending ask its row, old or filed by the return, can carry, which `reap_ask_held` returns.
    #[cfg(test)]
    fn ask_carried(&self, it: &Value) -> bool {
        Ere::new(PENDING_ASK).is_match(&key_text(it, "hold"))
            && row_home(it, &|p| self.boarded.contains(p))
            && self.followers_carried(&key_text(it, "slug"))
    }

    /// Every queued item a reap step returns to its row (`returned`, `ask_carried`).
    #[cfg(test)]
    fn moved(&self) -> Vec<&'a Value> {
        let asks = self.queued.iter().filter(|it| self.ask_carried(it));
        let returned = self.returned().into_iter().map(|(it, _)| it);
        returned.chain(asks.copied()).collect()
    }

    /// Every queued item with a hold, whatever its kind and whether or not a step moves it: the queue
    /// holds only work that can start now, so one that stays held is the fault the check names. Not a
    /// desk wait (hold.rs desk_wait: behind a turn, or the human away), which clears by its own path, not
    /// a wait the queue is the one home of (queue_home), and not an item with no hold shown.
    pub fn held(&self) -> Vec<&'a Value> {
        let held = |it: &&&Value| {
            let why = why(it);
            !why.is_empty()
                && !(gatetag::leads_with(&why, "hold")
                    && [" (behind ", " (desk:"].iter().any(|d| why.contains(d)))
                && (dead(&why) || !self.queue_home(it, &why))
        };
        self.queued.iter().filter(held).copied().collect()
    }

    /// A wait whose one home is the queue by its writer's own contract, so no step should move it
    /// (ar-13003, ar-12084: queue-held came back after three reap fixes on these):
    /// - a validate item after its live author, or an item after live reviews alone: the two sides of a
    ///   review pair, which dispatch queues together (addsteps admit `queue_holds`); the author's PR or
    ///   the verdict starts it;
    /// - a land step on the PR its pair's validate reviewed (REVIEWED_PR): admit queues it held
    ///   (`queue_holds`), the reap leaves it (OPEN_PR), and that PR's merge starts it;
    /// - a machine filer's item with no row (no return files one but adopt-prs', hold::files_row_kind) on a dated
    ///   `at:` or a PR still open: the clock or the merge starts it, and a return would drop the gate
    ///   its filer files it again without. Any other hold on one (a pause, an rbw entry, a file, an
    ///   ask) waits on a person or a step, so it counts.
    fn queue_home(&self, it: &Value, why: &str) -> bool {
        let pair = self.deps(why).is_some_and(|d| {
            let all = |slugs: &HashSet<String>| d.iter().all(|s| slugs.contains(s));
            all(&self.reviews) || (is_review(it) && all(&self.live))
        });
        let self_clearing = matches!(Gate::parse(why), Some(Gate::Moment(_)))
            || self.at.is_match(why)
            || self.pr.is_match(why);
        let rowless_auto =
            key_text(it, "row").is_empty() && key_text(it, "from").starts_with("auto:");
        pair || self.reviewed.is_match(why) || (rowless_auto && self_clearing)
    }

    /// A line an item of `held` queued before `cut`: a reap step that failed (its log says why), a
    /// path that queued a held item, or one no step moves, which nothing else would clear.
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
            format!("{} ({}, queued {at})", key_text(it, "slug"), why(it))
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
pub(super) fn reap() -> i32 {
    let read = active_whole();
    if !read.ok() {
        let why = sys::last_line(&read);
        sys::logline(&format!("reap: held queue items were not read: {why}"));
        return 0;
    }
    let items = hold_files(json::values(&read.out));
    for (slug, why) in Queue::of(&items).roots() {
        let stamp = sys::dir().join("held-rows-failed").join(&slug);
        let back =
            format!("held in the queue ({why}): it waits on its board row, which carries its gate");
        let ran = sys::queue(&["return", &slug, "--class", "wait", "--why", &back])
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

    /// Every project has a lab sheet but `nosheet`.
    fn q(items: &[Value]) -> Queue<'_> {
        Queue::with(items, &|p| p != "nosheet")
    }

    fn roots(items: &[Value]) -> Vec<String> {
        let roots = q(items).roots();
        roots.into_iter().map(|(slug, _)| slug).collect()
    }

    fn held(items: &[Value]) -> Vec<String> {
        let held = q(items).moved();
        held.into_iter().map(|it| key_text(it, "slug")).collect()
    }

    /// The hold strings are the ones agent-queue prints (hold.rs taken_wait, rbw_pending). A held item
    /// two writers left in queued/ after its add, `takes` and `rbw`, is ar-10554.
    #[test]
    fn a_waiting_gate_a_missing_rbw_entry_and_a_dead_own_gate_return_an_item_with_its_work() {
        let takes = "takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)";
        let new = "rbw:infra/k (not in rbw yet)";
        let own =
            "takes ar-8, whose gate #after/ar-9 never clears: after ar-9: that row was dropped";
        let items = [
            it("takes", takes, "{}"),
            it("rbw", new, "{}"),
            it("ar-8", own, "{}"),
            // its own PR, branch or salvage goes with it, and its row's promote reopens it (ar-11992)
            it("owned", new, r##"{"open_pr":"o/r#4"}"##),
            it("branched", new, r#"{"branch":"b"}"#),
            it("salvaged", new, r#"{"salvage":"s"}"#),
            // an item another item filed goes back too, and its promote reopens it with its fields
            it("step", new, r#"{"from":"item:a"}"#),
            // none of these: a dead gate on another row, a gate or a listing nothing could read, no
            // row, a red, a shared row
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
            it("validate", new, r#"{"tags":"x validate"}"#),
            it("shared", new, r#"{"row":"ar:sh"}"#),
            it("sharer", "", r#"{"row":"ar:sh"}"#),
        ];
        let back = [
            "takes", "rbw", "ar-8", "owned", "branched", "salvaged", "step",
        ];
        assert_eq!(roots(&items), back);
        assert_eq!(held(&items), back);
    }

    /// Unmerged work on its own row's dead gate goes back with the item, once stranded queued (ar-11570):
    /// the board's dead-gate steps reach the row once no item names it, and its promote reopens the item.
    #[test]
    fn a_branch_or_salvage_on_its_own_rows_dead_gate_returns_with_the_item() {
        let own = |slug: &str| {
            format!("takes {slug}, whose gate #after/ar-9 never clears: after ar-9: that row was dropped")
        };
        let items = [
            it("ar-1", &own("ar-1"), r#"{"branch":"b"}"#),
            it("ar-2", &own("ar-2"), r#"{"salvage":"s"}"#),
            it(
                "ar-4",
                &own("ar-4"),
                r##"{"branch":"b","open_pr":"o/r#4"}"##,
            ),
            // none of these: a dead gate on another row, no row
            it("ar-3", &own("ar-7"), r#"{"branch":"b"}"#),
            it("ar-6", &own(""), r#"{"row":"","branch":"b"}"#),
        ];
        assert_eq!(roots(&items), ["ar-1", "ar-2", "ar-4"]);
        let cut = clock::from_utc_iso("2026-12-02T10:00:00Z").unwrap();
        let lines = Queue::of(&items).overdue(cut);
        assert_eq!(
            lines[0],
            format!("ar-1 ({}, queued 2026-12-01T10:00:00Z)", own("ar-1"))
        );
        // the check names the two a step cannot move too: a dead gate on another row, no row
        assert_eq!(lines.len(), 5);
        assert_eq!(Queue::of(&items).moved().len(), 3);
    }

    /// ar-11989: 20 items sat queued on hold:ar-8003-rewrites, the human's pause, that no reap read.
    #[test]
    fn a_held_agent_hold_returns_an_item_and_a_desk_turn_or_a_failed_check_does_not() {
        let pause =
            "hold:ar-8003-rewrites (since 2026-12-28T15:54:28-0800 by hub/dotfiles:1: paused)";
        let items = [
            it("paused", pause, "{}"),
            it("owned", pause, r##"{"open_pr":"o/r#4"}"##),
            it("branched", pause, r#"{"branch":"b"}"#),
            // none of these: a desk turn, a failed check, no row
            it("turn", "hold:mac-desktop (behind ar-2, auth)", "{}"),
            it("starting", "hold:mac-desktop (behind ar-2, starting)", "{}"),
            it(
                "away",
                "hold:mac-desktop (desk:auth waits for the human, away)",
                "{}",
            ),
            it("unread", "hold:x (agent-hold check failed, exit 2)", "{}"),
            it("norow", pause, r#"{"row":""}"#),
        ];
        assert_eq!(roots(&items), ["paused", "owned", "branched"]);
        assert_eq!(held(&items), ["paused", "owned", "branched"]);
        assert_eq!(Queue::of(&items).roots()[0].1, pause);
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
        // c has a PR, which stays on its returned item
        assert_eq!(
            held(&chain(r##"{"after":"b","open_pr":"o/r#1"}"##)),
            ["a", "b", "c"]
        );
        // stacked after an item with a PR: its row's `#after/` gate stays pending while that row is open
        let stacked = [
            it("base", "", r##"{"open_pr":"o/r#1"}"##),
            it("a", "after base", r#"{"after":"base"}"#),
        ];
        assert_eq!(held(&stacked), ["a"]);
    }

    /// ar-12003: a `pr:` hold and a phase a follower its return carries kept queued were gated items
    /// left queued after ar-11992.
    #[test]
    fn an_open_pr_and_a_followed_pause_return() {
        let pause = "hold:ar-8003-rewrites (since 2026-12-28T15:54:28-0800 by x: paused)";
        let items = [
            it("pr", "pr:o/r#7109 not merged", "{}"),
            it("lead", pause, r##"{"open_pr":"o/r#1"}"##),
            it("next", "after lead", r#"{"after":"lead","row":"ar:n"}"#),
            it("then", "after next", r#"{"after":"next","row":"ar:t"}"#),
            // none of these: a validate's review, a PR closed unmerged, an item with no row that no
            // return files one for (a red's on an ask, ar-12008)
            it("review", "pr:o/r#7 not merged, which v7 reviewed", "{}"),
            it(
                "closed",
                "pr:o/r#8 closed unmerged, never releases: drop the item or set its tags without it",
                "{}",
            ),
            it("red", "ask:k=a+b (pending)", r#"{"row":"","from":"auto:red"}"#),
            // a gate on its own PR, which the return drops (ar-4042), so its row would start at once
            it("own", "pr:o/r#9 not merged", r##"{"pr":"o/r#9"}"##),
            // an item with no row on a pause gets one filed (row_filed)
            it("session", pause, r#"{"row":"","from":"session"}"#),
        ];
        assert_eq!(roots(&items), ["pr", "lead", "session"]);
        // next goes along with lead, and then goes back on its own after next: both are live items with a row
        assert_eq!(held(&items), ["pr", "lead", "next", "then", "session"]);
    }

    #[test]
    fn a_leader_stays_queued_while_a_follower_its_return_cannot_carry_waits_on_it() {
        // lead, next: next has no row; asked, busy: busy's row is worked by resume
        let pause = "hold:x (since 2026-12-28T15:54:28-0800 by x: paused)";
        let items = [
            it("lead", pause, "{}"),
            it("next", "after lead", r#"{"after":"lead","row":""}"#),
            it("solo", pause, r#"{"row":"ar:s"}"#),
            it(
                "pinned",
                "after solo other",
                r#"{"after":"solo other","row":"ar:p"}"#,
            ),
            it("other", "", r##"{"row":"ar:o","open_pr":"o/r#2"}"##),
            // on an ask too: a follower whose row another live item works is never un-started under it
            it("asked", "ask:k=a+b (pending)", "{}"),
            it("busy", "after asked", r#"{"after":"asked","row":"ar:b"}"#),
            it("resume", "", r#"{"row":"ar:b"}"#),
        ];
        // pinned waits on an item with a PR too, which its row's `#after/` gate carries (ar-12145); solo
        // goes back with it, and the ones whose follower has no row of its own stay
        assert_eq!(held(&items), ["solo", "pinned"]);
    }

    /// hc-2407 sat queued on an `at:` hours away under a rule that kept the last day's (ar-12064).
    #[test]
    fn an_at_hold_returns_however_near() {
        let own = it("own", "at:2026-12-29T15:00", "{}");
        let row = it(
            "row",
            "takes ar-1, whose gate #at/x waits: at 2026-12-29T15:00",
            "{}",
        );
        let items = [
            own,
            row,
            // a dated job has no row: its return files one, gated on its date, and its promote
            // reopens the job with its `run` (ar-12146)
            it(
                "deploy",
                "at:2026-12-29T15:00",
                r#"{"row":"","mode":"job","from":"item:a","run":"deploy-step x"}"#,
            ),
            // none of these: a daily window, a job on a project with no sheet, a job a machine filer refiles
            it("window", "at:20:00", "{}"),
            it(
                "nosheet",
                "at:2026-12-29T15:00",
                r#"{"row":"","mode":"job","run":"x","project":"nosheet"}"#,
            ),
            it(
                "auto",
                "at:2026-12-29T15:00",
                r#"{"row":"","mode":"job","run":"x","from":"auto:x"}"#,
            ),
            it(
                "plain",
                "at:2026-12-29T15:00",
                r#"{"row":"","from":"item:a"}"#,
            ),
        ];
        // an item that is no job gets its row filed too (row_filed)
        assert_eq!(held(&items), ["own", "row", "deploy", "plain"]);
        let why = "held until 2026-12-29T15:00".to_string();
        assert_eq!(q(&items).roots()[0], ("own".to_string(), why));
    }

    /// db-1034 sat queued after ar-12305, a board row no item had, and ask-5fw5ep, an ask's follow-up
    /// with no row, behind a file: the return carries both (writers.rs after_gates, humanwork
    /// return_files_row), so the reap returns both (ar-12084). Four more sat queued after a live item with
    /// no row, whose slug their gate names.
    #[test]
    fn an_after_on_a_board_row_and_a_rowless_follow_up_behind_a_file_return() {
        let items = [
            it("onrow", "after ar-99", r#"{"after":"ar-99"}"#),
            it(
                "ask",
                "file a/b.rs, which ar-1 changes",
                r#"{"row":"","from":"ask:x"}"#,
            ),
            it("lv", "", r#"{"row":"","state":"running"}"#),
            it("onlive", "after lv", r#"{"after":"lv"}"#),
            // not this one: after an id no item or row has
            it("onslug", "after ask-x", r#"{"after":"ask-x"}"#),
        ];
        assert_eq!(held(&items), ["onrow", "ask", "onlive"]);
        let why = "waits after ar-99".to_string();
        assert_eq!(q(&items).roots()[0], ("onrow".to_string(), why));
    }

    /// Ten items sat queued behind another's files with no hold shown, the oldest for 11 days (ar-12064).
    #[test]
    fn an_item_behind_anothers_file_returns_to_its_row() {
        let file = "file a/b.rs, which hc-2271 changes";
        let items = [
            it("locked", file, "{}"),
            it("next", "after locked", r#"{"after":"locked"}"#),
            // a shaping item goes back too: bk-376 sat queued behind the phase before it (ar-12084)
            it("shaped", file, r#"{"tags":"shaping"}"#),
            // none of these: no row, a shared row
            it("norow", file, r#"{"row":""}"#),
            it("shared", file, r#"{"row":"ar:sh"}"#),
            it("sharer", "", r#"{"row":"ar:sh"}"#),
        ];
        assert_eq!(held(&items), ["locked", "next", "shaped"]);
        assert_eq!(roots(&items), ["locked", "shaped"]);
    }

    /// ar-11963, a red on its board row with its own PR, sat queued on another PR's gate (pr 6928) that
    /// no step moved, so queue-held tripped until a hand cancel (ar-12801): its row carries the gate.
    #[test]
    fn a_red_on_its_row_gated_on_another_pr_returns_with_its_pr() {
        let gate = "pr/o/r/6928 not merged";
        let items = [
            it(
                "ar-11963",
                gate,
                r##"{"tags":"red watch pr/o/r/6928","pr":"o/r#7847"}"##,
            ),
            // none of these: a red with no row its return files, a validate's item
            it(
                "rowless",
                gate,
                r#"{"row":"","from":"auto:red","tags":"red"}"#,
            ),
            it("review", gate, r#"{"tags":"validate"}"#),
        ];
        assert_eq!(roots(&items), ["ar-11963"]);
        assert_eq!(q(&items).roots()[0].1, gate);
    }

    /// dotfiles-private#903's adopt item and freqtrade#29's keeper, each parked by its session with an `after:`
    /// and requeued for its next try, sat queued with no row and tripped queue-held (ar-13416).
    #[test]
    fn an_adopted_pr_with_no_row_behind_an_open_after_returns_to_a_new_row() {
        let adopt = |more: &str| {
            format!(r##"{{"row":"","from":"auto:adopt","tags":"adopt","pr":"h/o/r#903"{more}}}"##)
        };
        let items = [
            it("pr-o-r-903", "after ar-13048", &adopt("")),
            it(
                "pr-o-r-29-keep-e60b47c",
                "after hc-2505",
                &adopt(r#","keeps":"tr-717""#),
            ),
            // none of these: no lab sheet, a filer that files its item again
            it("nosheet", "after ar-1", &adopt(r#","project":"nosheet""#)),
            it("red", "after ar-1", r#"{"row":"","from":"auto:red"}"#),
        ];
        assert_eq!(roots(&items), ["pr-o-r-903", "pr-o-r-29-keep-e60b47c"]);
    }

    #[test]
    fn a_machine_filer_files_a_row_only_behind_an_ask_but_adopt_behind_any_gate() {
        for from in ["auto:validate", "auto:epics"] {
            assert!(
                hold::files_row_kind(from, true) && !hold::files_row_kind(from, false),
                "{from}"
            );
        }
        assert!(hold::files_row_kind("auto:adopt", false));
        assert!(!hold::files_row_kind("auto:red", true));
        assert!(hold::files_row_kind("session", false));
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
            // a follower with no row of its own keeps its leader queued on the ask
            it("kept", ask, "{}"),
            it("rowless", "after kept", r#"{"after":"kept","row":""}"#),
            // one that also waits on an item outside the chain goes back on its own, gated on both rows
            it("also", ask, "{}"),
            it(
                "both",
                "after also out",
                r##"{"after":"also out","open_pr":"o/r#3"}"##,
            ),
            it("out", "", r##"{"open_pr":"o/r#4"}"##),
            // no row, but the return behind the ask files one (ar-12008): a session's item, or an
            // adopt, validate or epic check item; another machine filer's is its filer's to file again
            it("session", ask, r#"{"row":"","from":"session"}"#),
            it("adopt", ask, r#"{"row":"","from":"auto:adopt"}"#),
            it("red", ask, r#"{"row":"","from":"auto:red"}"#),
            it("epic", ask, r#"{"row":"","from":"auto:epics"}"#),
            // a project with no lab sheet: the return files no row, so it stays queued on the ask
            it(
                "nosheet",
                ask,
                r#"{"row":"","from":"session","project":"nosheet"}"#,
            ),
        ];
        // led goes back with next, which has its own row and keeps its PR on its item (ar-12003)
        assert_eq!(
            held(&items),
            [
                "next", "both", "asked", "board", "owned", "branched", "led", "session", "adopt",
                "epic"
            ]
        );
        assert_eq!(roots(&items), ["next", "both"]);
    }

    #[test]
    fn a_held_item_is_overdue_by_its_last_queueing() {
        let hold = "rbw:infra/k (not in rbw yet)";
        let requeued = r#"{"requeued":"2026-12-02T10:00:00Z"}"#;
        let items = [it("old", hold, "{}"), it("again", hold, requeued)];
        let cut = clock::from_utc_iso("2026-12-02T10:00:00Z").unwrap();
        let q = Queue::of(&items);
        assert_eq!(
            q.overdue(cut),
            [format!("old ({hold}, queued 2026-12-01T10:00:00Z)")]
        );
        assert_eq!(q.overdue(cut + 1).len(), 2);
    }

    /// The check counts what no step moves, whatever its kind, and lets be only a desk turn (ar-12146)
    /// and a wait the queue is the one home of (ar-13003).
    #[test]
    fn the_check_counts_every_queued_hold_but_a_desk_turn() {
        let items = [
            it(
                "nosheet",
                "at:20:00",
                r#"{"row":"","from":"session","project":"nosheet"}"#,
            ),
            it(
                "red",
                "file a/b.rs, which hc-2271 changes",
                r#"{"tags":"red"}"#,
            ),
            it("outside", "", r#"{"outside_hold":"ask:k (pending)"}"#),
            it("free", "", "{}"),
            it("desk", "hold:unity (behind c, unity-build)", "{}"),
            it("away", "hold:x (desk:auth waits for the human, away)", "{}"),
            it("run", "after x", r#"{"state":"running"}"#),
        ];
        let held: Vec<String> = q(&items)
            .held()
            .iter()
            .map(|it| key_text(it, "slug"))
            .collect();
        assert_eq!(held, ["nosheet", "red", "outside"]);
    }

    /// ar-13003: queue-held came back on land steps waiting on their pair's reviewed PR and on a rowless
    /// epic verify held to a date, each queued by its writer's own contract.
    #[test]
    fn the_check_lets_be_a_wait_the_queue_is_the_one_home_of_unless_it_never_clears() {
        let reviewed = "pr:o/r#7915 not merged, which validate-ar-1 reviewed";
        let epic = r#"{"row":"","from":"auto:epics","tags":"verify at/2026-12-31/2100"}"#;
        let items = [
            it("land", reviewed, r#"{"row":"","from":"item:ar-1","after":"validate-ar-1"}"#),
            it("landrow", &reviewed.replace("7915", "7996"), r#"{"after":"validate-ar-1"}"#),
            it("verify", "at/2026-12-31/2100", epic),
            // a red triage files again: no return files it a row
            it("open", "pr:o/r#9 not merged", r#"{"row":"","from":"auto:red"}"#),
            // these count: a PR its validate reviewed closed unmerged, a machine filer's item whose hold
            // never clears, and one on a hold a person or a step clears (an ask, a pause, an rbw entry)
            it(
                "closed",
                "after v closed ok, but o/r#8, the PR it reviewed, closed unmerged, dead: it never releases; settle-after --all sends it back to its row",
                r#"{"row":""}"#,
            ),
            it(
                "deadauto",
                "after x closed cancelled, dead: it never releases (queue x again, or set after= without it)",
                epic,
            ),
            it("askepic", "ask:k=a+b (pending)", epic),
            it("pausedauto", "hold:x (since 2026-12-28T15:54:28-0800 by x: paused)", epic),
            it("rbwauto", "rbw:infra/k (not in rbw yet)", epic),
        ];
        let held: Vec<String> = q(&items)
            .held()
            .iter()
            .map(|it| key_text(it, "slug"))
            .collect();
        assert_eq!(
            held,
            ["closed", "deadauto", "askepic", "pausedauto", "rbwauto"]
        );
    }

    /// ar-12084: a review queued behind its running author tripped queue-held on every pair.
    #[test]
    fn a_review_pair_waits_in_the_queue_until_its_other_side_is_gone() {
        let review = r#"{"row":"","from":"auto:validate","tags":"validate"}"#;
        let items = [
            it("author", "", r#"{"state":"running"}"#),
            it("v", "after author", review),
            it("land", "after v", r#"{"after":"v"}"#),
            // these count: a review after no live author, and one on a hold that is no part of its pair
            it("lost", "after gone", review),
            it(
                "paused",
                "hold:x (since 2026-12-28T15:54:28-0800 by x: paused)",
                review,
            ),
            // an item that waits on more than the review goes back to its row
            it("more", "after v author", r#"{"after":"v author"}"#),
        ];
        let q = q(&items);
        let slugs = |v: Vec<&Value>| -> Vec<String> {
            v.into_iter().map(|it| key_text(it, "slug")).collect()
        };
        assert_eq!(slugs(q.held()), ["lost", "paused", "more"]);
        assert_eq!(slugs(q.moved()), ["more"]);
    }

    #[test]
    fn an_item_with_no_hold_names_its_first_outside_one() {
        let v = it("a", "", r#"{"outside_hold":"ask:k (pending), at:x"}"#);
        assert_eq!(why(&v), "ask:k (pending)");
    }
}
