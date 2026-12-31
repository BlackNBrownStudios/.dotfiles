//! The machine a start of an item lands on (host_takers, pick_item, route_place). Which harnesses may
//! take it, cheapest first, is routing.rs's; the machines are place.rs's table. Placement is one rule for every start: cost picks the harness, then
//! the roomiest machine that runs it takes the start.
//!
//! Its `fleet-dispatch store` ops, each with the machine table and the item (`var item`) on stdin and
//! the pass's settings in the environment (place_store in hosts.sh, route_store in trainee.sh):
//! host-takers [--may may]       the machines provisioned for the item, a line each, in the inventory's order; with
//!                              --may, also a placed worker the last probe could not reach (oom_ask)
//! workflow-scope-why --host H  why machine H (empty: here) cannot push the item's workflow change, or nothing
//! route-place [--verdict V] [--host H]
//!     `<rc> NUL <harness> NUL <model> NUL <host> NUL <why> NUL`: the first candidate a machine runs, on
//!     H (where the pick put it, empty for here) or moved off it; rc 1 for none, 2 when claude was the one to try, 3 when no pass could place it: the op then files its ask (stuck.rs refused_ask)
//! unplaced                     a line for each project and reason no worker could take its queued items (`var queue`, not `var item`)
//! room-fits --room N --before N
//!     `<fits> <runnable>`: the queued items nothing holds (`var queue`) and the starts up to room N they make now; fits is null when
//!     it is 0 only because the round's own launches took a room that fit some (before: the room without them)

use super::held::lanes;
use super::lease::{Lease, Ties};
use super::op::{int, line, lines, Ops};
use super::pace::{has_tag, num};
use super::place::{Table, UNREACHABLE};
use super::routing::{agent, Pass, Router};
use super::stack::{own_repo_stack, stack_dir};
use super::startrows::item_units;
use super::{key_text, sys, worker};
use agent_core::fmt::noun;
use fleet_base::call::{emit, say, Call};
use fleet_base::json::{self, Value};
use fleet_store::queue::hold::has_word;
use std::collections::BTreeMap;
use std::path::Path;

/// What a `local` machine's share loses, so it ranks below every other.
const LOCAL_LAST: i64 = 1000; // mechanism: a share is at most 100

/// Whether a checkout holds a PR's repo: the PR, the item's project and the checkout.
type HoldsPr = Box<dyn Fn(&str, &str, &str) -> bool>;

/// Everything a placement reads.
pub(super) struct Placer {
    router: Router,
    pass: Pass,
    pub(super) t: Table,
    pub(super) lease: Lease,
    pub(super) it: Value,
    slug: String,
    pub(super) dir: String,
    /// The day's verdict cached for the item, null for none, and that read by slug (lane_cached).
    cached: Value,
    lanes: Box<dyn Fn(&str) -> Value>,
    /// Whether this machine's gh token holds the workflow scope.
    scope: Box<dyn Fn() -> bool>,
    /// Whether this machine holds a checkout an open PR's worktree can be cut from.
    holds_pr: HoldsPr,
    /// Whether the PR is provably of the checkout's own repo (stack.rs own_repo_stack).
    own_repo: HoldsPr,
}

/// Why a machine (empty: this one) cannot push the item's change: it is tagged needs:workflow-scope
/// and the machine's gh token lacks that scope (`scope` for this one), `ghwf` in a worker's kit.
pub(super) fn workflow_scope_why(
    t: &Table,
    it: &Value,
    host: &str,
    scope: &dyn Fn() -> bool,
) -> Option<String> {
    if !has_tag(it, "needs:workflow-scope") {
        return None;
    }
    let holds = if host.is_empty() {
        scope()
    } else {
        t.kit_now(host).is_some_and(|k| has_word(&k, "ghwf"))
    };
    let at = if host.is_empty() {
        "this machine"
    } else {
        host
    };
    (!holds).then(|| format!("its work may change .github/workflows (needs:workflow-scope), which only a host whose gh token holds the workflow scope can push to, and {at} has none"))
}

/// route_place's answer.
#[derive(Debug, PartialEq, Default)]
struct Placed {
    rc: i32,
    harness: String,
    model: String,
    host: String,
    why: String,
}

/// The free share of a machine, a whole percent: the lesser of its memory's and the pace's CPU
/// headroom (the pace on its cores less its load, the cores its pods book and the `unseen` cores
/// its load does not show yet) over that capacity. A machine is as full as its fullest resource.
fn room_share(mem: i64, load: f64, cores: f64, booked: f64, unseen: f64, t: &Table) -> i64 {
    let cap = cores * num(&t.knobs.max_load);
    let cpu = if cap > 0.0 {
        (cap - load - booked - unseen) * 100.0 / cap
    } else {
        0.0
    };
    cpu.min(mem as f64).round_ties_even().max(0.0) as i64
}

/// A machine's free share, less what this pass's starts there took since its probe: each takes its
/// slot's part of the memory share and counts as a start in its CPU, so a pass spreads its starts.
/// 0 for a row with no probe, so every listed worker goes ahead of it.
fn host_share(t: &Table, name: &str) -> i64 {
    let Some(probe) = t.get("probe", name).filter(|p| !p.is_empty()) else {
        return 0;
    };
    let mut f = probe.split_whitespace();
    let cores = f.nth(1).unwrap_or("1");
    let word = |n| t.room_word(name, n).parse::<i64>().unwrap_or(0);
    let (slots, free) = (word(0), t.free(name));
    let unseen = num(t.room_word(name, 1)) + (slots - free) as f64;
    let share = if slots > 0 {
        word(2) * free / slots
    } else {
        word(2)
    };
    let cores = t.agent_cores(name).map_or(num(cores), |n| n as f64);
    let booked = t.booking(name).0.f();
    room_share(share, num(&t.judged_load(name).0), cores, booked, unseen, t)
}

impl Placer {
    pub(super) fn load(c: &Call) -> Result<Placer, String> {
        let (router, t) = (Router::load()?, Table::load(c)?);
        let it = json::parse(t.var("item").trim()).unwrap_or(Value::Null);
        let mut p = Placer {
            lanes: Box::new(lanes()),
            lease: Lease::load(),
            scope: Box::new(worker::workflow_scope_held),
            holds_pr: Box::new(|pr, project, dir| stack_dir(pr, project, dir).is_some()),
            own_repo: Box::new(own_repo_stack),
            router,
            pass: Pass::load(),
            t,
            it: Value::Null,
            slug: String::new(),
            dir: String::new(),
            cached: Value::Null,
        };
        p.take(it);
        Ok(p)
    }

    /// Turn to that item.
    pub(super) fn take(&mut self, it: Value) {
        self.slug = key_text(&it, "slug");
        self.dir = self.router.gate.repo_path(&project(&it));
        self.cached = (self.lanes)(&self.slug);
        self.it = it;
    }

    /// Whether a start of the item on harness `h` takes up a thread that is on this machine.
    fn resumes(&self, h: &str) -> bool {
        Router::resume_thread(&self.router.sources, &self.it, h).is_some()
    }

    /// The harness a start of the item runs, which a worker must run; none when only this machine
    /// takes it, by design: a red (its watch state, runner logs and units are here), a cloud-ok or
    /// trainee-batch tag, a stack on an open PR of another repo (stacked_elsewhere), a thread it
    /// resumes here, or an item tied to a lease that this machine holds or no machine is known to.
    /// A heavy item, a plan item and a stack on a PR of its own repo go to a worker too.
    pub(super) fn host_agent(&self) -> Option<String> {
        let it = &self.it;
        let tied = !self.lease.ties(it).causes.is_empty();
        if tied && self.lease.host().unwrap_or_default().is_empty() {
            return None;
        }
        // A red stays here, unless another machine holds the lease it needs: its session found it
        // cannot fix the red here, and nowhere else may start it (ar-4554).
        if !tied && has_tag(it, "red")
            || self.stacked_elsewhere()
            || has_tag(it, "cloud-ok")
            || has_tag(it, "trainee-batch")
        {
            return None;
        }
        let on = match self.pass.floor.as_deref() {
            Some(floor) if !floor.is_empty() => floor.to_string(),
            _ => {
                let routed = self.router.route(it, &self.cached, &self.pass);
                let first = routed.ok.into_iter().next();
                first.map_or_else(|| agent(it), |(h, _)| h)
            }
        };
        (!self.resumes(&on)).then_some(on)
    }

    /// Why this machine cannot cut the item's worktree: no checkout at the repo its project maps, or
    /// none of the open PR's repo it is stacked on. A project that maps none is startfresh.rs's to
    /// refuse. The disk, not the roster: razer-laptop held the lease with no unity-core clone and
    /// each pass started one there, 60 failed runs in two days (ar-7614).
    pub(super) fn own_checkout_why(&self) -> Option<String> {
        checkout_why(&self.it, &self.dir, &*self.holds_pr)
    }

    /// Whether the item is stacked on an open PR whose repo is not the checkout its project maps:
    /// its worktree is cut in that repo's checkout here (stack.rs), which a worker's roster need not
    /// list, so it starts here alone. A stack on a PR of its own repo goes to a worker like any item:
    /// the worker's `wt new --base` fetches and cuts from the PR head. Why: every validate item was
    /// held here, and with this machine's memory room at 0 they waited 1 to 2 hours while workers
    /// started normal items (ar-11821).
    pub(super) fn stacked_elsewhere(&self) -> bool {
        let pr = stacked_pr(&self.it);
        !pr.is_empty() && !(self.own_repo)(&pr, &project(&self.it), &self.dir)
    }

    pub(super) fn workflow_scope_why(&self, host: &str) -> Option<String> {
        workflow_scope_why(&self.t, &self.it, host, &*self.scope)
    }

    /// Whether the worker's probed kit says its gh token holds the workflow scope.
    fn pushes_workflows(&self, name: &str) -> bool {
        has_word(self.t.get("kit", name).unwrap_or(""), "ghwf")
    }

    /// Whether that roster row lists the item's repo.
    fn lists_repo(&self, row: &Value) -> bool {
        let repos = row.at("repos").items();
        repos.iter().any(|d| d.as_str() == Some(&self.dir))
    }

    /// Whether the worker's probe found no checkout at the item's repo though the roster lists it:
    /// the play that clones it has not run there, and a start would die in the worker's wt.
    fn lacks_clone(&self, name: &str) -> bool {
        let missing = self.t.get("missing", name).unwrap_or("");
        missing.lines().any(|d| d == self.dir)
    }

    /// The machines provisioned for the item, in the inventory's order, this one last when the
    /// roster does not list it, for a start on `agent` (host_agent). An item tied to a lease has one
    /// taker at most, its holder. With `first`, only the machines whose `first` names a class of the
    /// item: a trainee floor start.
    fn takers(&self, agent: Option<&str>, first: bool) -> Vec<String> {
        self.takers_with(agent, first, false)
    }

    /// takers, and with `may` also a placed worker that lists the repo but the last probe could
    /// not reach: it may take the item once back, so oom_ask raises no ask while one is only offline.
    fn takers_with(&self, agent: Option<&str>, first: bool, may: bool) -> Vec<String> {
        let (t, me) = (&self.t, &self.t.me);
        let classes = self.first_classes();
        if first && classes.is_empty() {
            return vec![];
        }
        let ties = self.lease.ties(&self.it);
        let holder = match ties.causes.is_empty() {
            true => String::new(),
            false => self.lease.host().unwrap_or_default(),
        };
        let wants = |row: &Value| {
            let named = row.at("first").items();
            !first
                || named
                    .iter()
                    .any(|c| c.as_str().is_some_and(|c| classes.contains(&c)))
        };
        let mut rows = t.roster.clone();
        if t.row(me).is_none() {
            rows.push(Value::obj(vec![("name", Value::Str(me.clone()))]));
        }
        rows.iter()
            .filter(|row| wants(row))
            .filter(|row| match row.str_at("name") {
                name if name == me => self.own_takes(&ties, agent),
                name => {
                    (holder.is_empty() || name == holder)
                        && agent.is_some_and(|a| {
                            self.worker_takes(row, a) || (may && self.offline_lister(row))
                        })
                }
            })
            .map(|row| row.str_at("name").to_string())
            .collect()
    }

    /// The classes a roster row's `first` may name that the item is of.
    fn first_classes(&self) -> Vec<&'static str> {
        match self.pass.floor {
            Some(_) => vec!["trainee"],
            None => vec![],
        }
    }

    /// Whether this machine may take the item: it has a checkout here, a harness it runs (it alone
    /// takes a start that names none), and no lease or token scope that holds the item off it.
    fn own_takes(&self, ties: &Ties, agent: Option<&str>) -> bool {
        agent.is_none_or(|a| self.t.own_runs(a))
            && (ties.causes.is_empty() || self.lease.why(ties, "").is_none())
            && self.workflow_scope_why("").is_none()
            && self.own_checkout_why().is_none()
    }

    /// Whether the roster lists the item's repo on a worker the last probe could not reach.
    fn offline_lister(&self, row: &Value) -> bool {
        !self.dir.is_empty()
            && self.lists_repo(row)
            && self.t.get("probe", row.str_at("name")) == Some(UNREACHABLE)
    }

    /// Whether a worker may take the item: the roster lists its repo there, it has cloned it, it runs
    /// the harness, and its token holds the scope the item needs.
    fn worker_takes(&self, row: &Value, agent: &str) -> bool {
        let name = row.str_at("name");
        !self.dir.is_empty()
            && self.lists_repo(row)
            && self.t.runs(name, agent)
            && !self.lacks_clone(name)
            && (!has_tag(&self.it, "needs:workflow-scope") || self.pushes_workflows(name))
    }

    /// The taker with the most free room that takes the item's run units now, the first in the
    /// inventory's order on a tie; none when no machine takes it. Passed over: a machine an earlier
    /// run of the item was OOM-killed on (`oom:`, ar-9741), and one this pass found no free worktree
    /// slot on (`slot_full`). A `local` machine (the workstation) ranks below every other, whichever
    /// machine holds the lease, and `first` never names it: it runs the human's sessions, and it was
    /// the roomiest worker and took 211 of 580 starts in three days (ar-7609).
    pub(super) fn place(&self, agent: Option<&str>, first: bool) -> Option<String> {
        let t = &self.t;
        let need = i64::from(item_units(&self.it));
        let oom = key_text(&self.it, "oom");
        let mut best: Option<(i64, String)> = None;
        for name in self.takers(agent, first) {
            let slot = if name == t.me { "." } else { &name };
            let full = t.get("slot_full", slot).unwrap_or("");
            let local = t.row(&name).is_some_and(|r| r.at("local").truthy());
            if has_word(&oom, &name)
                || (first && local)
                || t.why(&name, need).is_some()
                || (!self.dir.is_empty() && full.lines().any(|d| d == self.dir))
            {
                continue;
            }
            let share = host_share(t, &name) - if local { LOCAL_LAST } else { 0 };
            if best.as_ref().is_none_or(|(top, _)| share > *top) {
                best = Some((share, name));
            }
        }
        best.map(|(_, name)| name)
    }

    /// The one step that puts a start on a machine: route picks the harnesses by cost alone, and
    /// this takes the first a machine runs. Where the pick placed it (`at`, empty for here) keeps it
    /// when that machine runs the harness; else the roomiest that does, unless the item stays here
    /// by design, resumes a thread here, is a trainee floor start or no worker was probed. A pinned
    /// item moves too. Before it, a cached verdict was routed against this machine and dropped
    /// before its fresh one could move it, so no codex item left a lease holder with no codex login
    /// (ar-11070).
    fn route_place(&self, verdict: &Value, at: &str) -> Placed {
        let t = &self.t;
        let routed = self.router.route(&self.it, verdict, &self.pass);
        if routed.ok.is_empty() {
            return Placed {
                rc: routed.rc(),
                why: routed.why,
                ..Placed::default()
            };
        }
        let movable = t.workers().next().is_some()
            && self.pass.floor.is_none()
            && (!at.is_empty() || self.host_agent().is_some());
        let from = match (at, t.me.as_str()) {
            ("", "") => "this machine",
            ("", me) => me,
            (at, _) => at,
        };
        let (slug, mut whys) = (&self.slug, vec![]);
        for (h, m) in routed.ok {
            let runs = if at.is_empty() {
                t.own_runs(&h)
            } else {
                t.runs(at, &h)
            };
            let placed = |host: &str| Placed {
                rc: 0,
                harness: h.clone(),
                model: m.clone(),
                host: host.into(),
                why: routed.why.clone(),
            };
            if runs {
                return placed(at);
            }
            let why = if at.is_empty() {
                "this start is here, and this machine does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)".to_string()
            } else {
                format!("placed on {at}, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)")
            };
            if movable && !self.resumes(&h) {
                if let Some(host) = self.place(Some(&h), false) {
                    say(sys::TOOL, &format!("queue item {slug} moves from {from} to {host}: its lane verdict runs it on {h}, and {why}"));
                    return placed(if host == t.me { "" } else { &host });
                }
                say(sys::TOOL, &format!("queue item {slug} stays on {from}: its lane verdict runs it on {h}, {why}, and no machine that runs {h} has room"));
            }
            whys.push(format!("{h}: {why}"));
        }
        let before = Some(routed.why).filter(|w| !w.is_empty());
        Placed {
            rc: 1,
            why: before
                .into_iter()
                .chain(whys)
                .collect::<Vec<_>>()
                .join("; "),
            ..Placed::default()
        }
    }

    /// Why no worker could take this queued item on any pass, or none: a worker names it a taker, or
    /// it stays here by design. A worker that is merely busy still takes it later, so room is no
    /// reason; a gap in the workers' repo lists or a harness none runs is.
    fn gap(&self) -> Option<String> {
        let agent = self.host_agent()?;
        let mut takers = self.takers(Some(&agent), false).into_iter();
        if takers.any(|n| n != self.t.me) || self.dir.is_empty() {
            return None;
        }
        let dir = &self.dir;
        let rows = self.t.roster.iter().filter(|r| self.lists_repo(r));
        let on: Vec<String> = rows
            .map(|r| r.str_at("name").to_string())
            .filter(|n| *n != self.t.me)
            .collect();
        Some(if on.is_empty() {
            format!("no worker clones {dir}")
        } else if on.iter().all(|n| self.lacks_clone(n)) {
            format!(
                "{} lists {dir} but has no checkout there (its probe); run the fleet-worker play",
                on.join(" ")
            )
        } else if has_tag(&self.it, "needs:workflow-scope")
            && !on.iter().any(|n| self.pushes_workflows(n))
        {
            format!("held for the workflow scope (needs:workflow-scope): no worker lists ghwf in its kit; run gh auth refresh -s workflow on a worker that takes {}", project(&self.it))
        } else {
            format!("no worker runs {agent} ready")
        })
    }

    /// `gap` over the queued items, one line for each project and reason.
    fn unplaced(&mut self, queue: Vec<Value>) -> Vec<String> {
        let mut gaps: BTreeMap<(String, String), usize> = BTreeMap::new();
        for it in queue.into_iter().filter(|i| i.str_at("state") == "queued") {
            self.take(it);
            if let Some(why) = self.gap() {
                *gaps.entry((project(&self.it), why)).or_default() += 1;
            }
        }
        let one = |((p, why), n): (&(String, String), &usize)| {
            format!(
                "unplaceable: {p}, {n} {}: {why}",
                noun(*n, "queued item", "queued items")
            )
        };
        gaps.iter().map(one).collect()
    }

    /// The starts up to `room` those items make now: each takes its run units from the first machine
    /// that takes it and has them left, a worker's free ones or this machine's `units_free`. A
    /// worker's free unit is no start for an item that stays here by design or on a harness it does
    /// not run (ar-4935: room read 22 to 33 while this machine was full and every item was stacked).
    fn fits(&mut self, items: &[Value], room: i64) -> i64 {
        let own = self.t.var("units_free").parse().unwrap_or(0);
        let mut left: BTreeMap<String, i64> =
            (self.t.workers().map(|w| (w.to_string(), self.t.free(w)))).collect();
        left.insert(self.t.me.clone(), own);
        let mut n = 0;
        for it in items {
            if n >= room || left.values().all(|u| *u < 1) {
                break;
            }
            self.take(it.clone());
            let need = i64::from(item_units(it));
            let agent = self.host_agent();
            let open = |name: &String| {
                left.get(name).is_some_and(|u| *u >= need) && self.t.why(name, need).is_none()
            };
            if let Some(name) = self.takers(agent.as_deref(), false).into_iter().find(open) {
                *left.entry(name).or_default() -= need;
                n += 1;
            }
        }
        n
    }
}

/// The queued items nothing holds, which a pass could start.
fn runnable(queue: Vec<Value>) -> Vec<Value> {
    let open = |it: &Value| {
        it.str_at("state") == "queued"
            && matches!(it.at("hold"), Value::Null)
            && it.str_at("mode") != "job"
    };
    queue.into_iter().filter(open).collect()
}

/// The PR of the item's `stacked_on` (`<item>=<pr>`), empty when it is not stacked.
fn stacked_pr(it: &Value) -> String {
    let on = key_text(it, "stacked_on");
    on.split_once('=')
        .map_or(on.as_str(), |(_, r)| r)
        .to_string()
}

/// own_checkout_why for item `it` whose project maps checkout `dir`; `holds_pr` says whether a
/// checkout here holds the open PR the item is stacked on.
fn checkout_why(
    it: &Value,
    dir: &str,
    holds_pr: &dyn Fn(&str, &str, &str) -> bool,
) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    if !Path::new(dir).is_dir() {
        return Some(format!("this machine has no checkout of {dir}"));
    }
    let pr = stacked_pr(it);
    if pr.is_empty() || holds_pr(&pr, &project(it), dir) {
        return None;
    }
    let (repo, n) = sys::split_ref(&pr);
    Some(format!(
        "this machine has no checkout of {repo}, whose open PR #{n} it is stacked on"
    ))
}

/// Why this machine cannot cut item `it`'s worktree now, read from the project map and the disk
/// alone (no route table): what the `checkout` gate held it on, for the starved page.
pub(super) fn here_checkout_why(it: &Value, map: &Value) -> Option<String> {
    let dir = super::trainee_gate::repo_path(map, &project(it));
    checkout_why(it, &dir, &|pr, project, dir| {
        stack_dir(pr, project, dir).is_some()
    })
}

fn project(it: &Value) -> String {
    key_text(it, "project")
}

pub(crate) const OPS: &Ops = &[
    ("host-takers", &["--may"], 0, |c| {
        let p = Placer::load(c)?;
        let may = c.flag("--may") == Some("may");
        lines(p.takers_with(p.host_agent().as_deref(), false, may))
    }),
    ("workflow-scope-why", &["--host"], 0, |c| {
        let host = c.flag("--host").unwrap_or("");
        Ok(line(Placer::load(c)?.workflow_scope_why(host)))
    }),
    ("route-place", &["--verdict", "--host"], 0, |c| {
        let p = Placer::load(c)?;
        let verdict = c.flag("--verdict").and_then(json::parse);
        let verdict = verdict.unwrap_or(Value::Null);
        let got = p.route_place(&verdict, c.flag("--host").unwrap_or(""));
        if got.rc == 3 {
            // An item no pass starts goes back to its row behind one ask; a start that cannot park it skips it as before.
            super::stuck::refused_ask(&p.slug, &got.why);
        }
        let Placed {
            rc,
            harness,
            model,
            host,
            why,
        } = got;
        print!("{rc}\0{harness}\0{model}\0{host}\0{why}\0");
        Ok(0)
    }),
    ("unplaced", &[], 0, |c| {
        let mut p = Placer::load(c)?;
        let queue = json::values(p.t.var("queue"));
        lines(p.unplaced(queue))
    }),
    ("room-fits", &["--room", "--before"], 0, |c| {
        let (room, before) = (int(c, "--room")?, int(c, "--before")?);
        let mut p = Placer::load(c)?;
        let items = runnable(json::slurp(p.t.var("queue"), "the active queue")?);
        let fits = p.fits(&items, room);
        let took = fits == 0 && p.fits(&items, before) > 0;
        let fits = if took {
            "null".into()
        } else {
            fits.to_string()
        };
        emit(format!("{fits} {}", items.len()));
        Ok(0)
    }),
];

#[cfg(test)]
pub(super) mod tests {
    use super::super::place::tests::table;
    use super::*;

    const MAP: &str = r#"{"harnesses":{"codex":{"source":"codex","resume":true,"headless":true}}}"#;
    const ROWS: &str = r#"{"sources":[{"name":"codex","rank":1,"room":{"ok":true}}]}"#;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    /// A placement of `item` with place.rs's table (this machine `here` runs claude; `w1` and `w2`
    /// run codex too), its project cloned at /r/dot, on a pass with no account room.
    pub(in crate::dispatch) fn placer(item: &str) -> Placer {
        let mut t = table();
        for w in ["w1", "w2"] {
            t.set("harn", w, "codex");
        }
        Placer {
            router: Router::of(MAP, ROWS),
            pass: Pass::default(),
            t,
            lease: Lease::held_by(Some("")),
            it: v(item),
            slug: "fix-menu".into(),
            dir: "/r/dot".into(),
            cached: Value::Null,
            lanes: Box::new(|_| Value::Null),
            scope: Box::new(|| true),
            holds_pr: Box::new(|_, _, _| true),
            own_repo: Box::new(|_, _, _| true),
        }
    }

    /// Maps project `project` to checkout `dir`, the repo path `take` reads.
    pub(in crate::dispatch) fn repo_at(p: &mut Placer, dir: &str, project: &str) {
        p.router.gate.projects = v(&format!(r#"{{"paths":{{"{dir}":"{project}"}}}}"#));
    }

    fn cands(list: &[(&str, &str, f64)]) -> Value {
        let one = |(h, m, fit): &(&str, &str, f64)| {
            v(&format!(r#"{{"harness":"{h}","model":"{m}","fit":{fit}}}"#))
        };
        Value::obj(vec![(
            "candidates",
            Value::Arr(list.iter().map(one).collect()),
        )])
    }

    #[test]
    fn an_item_stays_here_by_design_or_names_the_harness_a_worker_must_run() {
        let agent = |item: &str| placer(item).host_agent();
        assert_eq!(agent("{}"), Some("claude".into()));
        assert_eq!(
            agent(r#"{"agent":"codex","model":"sol"}"#),
            Some("codex".into())
        );
        for here in [
            r#"{"tags":"red"}"#,
            r#"{"tags":"cloud-ok"}"#,
            r#"{"tags":"trainee-batch"}"#,
            r#"{"title":"kubectl get pods"}"#,
            r#"{"tags":"needs:cluster"}"#,
        ] {
            assert_eq!(agent(here), None, "{here}");
        }
        // Another machine holds the lease, so even a red goes there; with no known holder it stays.
        let mut p = placer(r#"{"tags":"red","title":"kubectl"}"#);
        p.lease = Lease::held_by(Some("w1"));
        assert_eq!(p.host_agent(), Some("claude".into()));
        assert_eq!(p.takers(Some("claude"), false), ["w1"]);
        p.lease = Lease::held_by(None);
        assert_eq!(p.host_agent(), None);
        // The cached verdict routes it.
        let mut p = placer("{}");
        p.cached = cands(&[("codex", "sol", 0.0)]);
        assert_eq!(p.host_agent(), Some("codex".into()));
    }

    #[test]
    fn a_stack_on_a_pr_of_its_own_repo_goes_to_a_worker_and_one_of_another_repo_stays_here() {
        let stacked = |own: bool| {
            let mut p = placer(r#"{"stacked_on":"x=o/r#1"}"#);
            p.own_repo = Box::new(move |pr, _, dir| {
                assert_eq!((pr, dir), ("o/r#1", "/r/dot"));
                own
            });
            p.host_agent()
        };
        // Its own checkout provably holds the PR (ar-11821).
        assert_eq!(stacked(true), Some("claude".into()));
        // NEGATIVE CONTROL: another repo's PR, or one it cannot tell, keeps it on this machine.
        assert_eq!(stacked(false), None);
    }

    #[test]
    fn a_stacked_validate_starts_on_a_worker_when_this_machine_has_no_slot() {
        // 2026-12-30: two ready reviews waited on the lease holder at load 5 (ar-12596). The
        // worker's worktree is cut from the PR head: stack_base reads it, wt new --host forwards it
        // as --base (tests/integ/worktree.bats, ar-11821).
        let dir = env!("CARGO_MANIFEST_DIR");
        let mut p = placer(r#"{"stacked_on":"validate-x=o/r#1"}"#);
        p.dir = dir.into();
        for row in p.t.roster.iter_mut() {
            row.put("repos", Value::Arr(vec![Value::Str(dir.into())]));
        }
        p.t.set("slot_full", ".", &format!("{dir}\n"));
        p.t.set("room", "w2", "0 0 0 - its memory");
        let agent = p.host_agent();
        assert_eq!(agent.as_deref(), Some("claude"));
        assert_eq!(p.place(agent.as_deref(), false).as_deref(), Some("w1"));
        // NEGATIVE CONTROL: a stack on another repo's PR has this machine alone as taker, so its
        // full slot holds it.
        p.own_repo = Box::new(|_, _, _| false);
        assert_eq!(p.host_agent(), None);
        assert_eq!(p.takers(None, false), ["here"]);
        assert_eq!(p.place(None, false), None);
    }

    #[test]
    fn takers_are_the_machines_that_clone_the_repo_and_run_the_harness() {
        let mut p = placer("{}");
        p.dir = env!("CARGO_MANIFEST_DIR").into();
        let row = |n: &str| {
            v(&format!(
                r#"{{"name":"{n}","repos":["{}"]}}"#,
                env!("CARGO_MANIFEST_DIR")
            ))
        };
        p.t.roster = vec![row("w1"), row("w2")];
        // This machine, unlisted, comes last.
        assert_eq!(p.takers(Some("claude"), false), ["w1", "w2", "here"]);
        assert_eq!(p.takers(Some("codex"), false), ["w1", "w2"]);
        assert_eq!(p.takers(None, false), ["here"]);
        p.t.set("missing", "w1", &format!("/x\n{}", p.dir));
        assert_eq!(p.takers(Some("claude"), false), ["w2", "here"]);
        // An unreachable worker that lists the repo may take it once back.
        p.t.set("probe", "w1", UNREACHABLE);
        assert_eq!(p.takers(Some("claude"), false), ["w2", "here"]);
        assert_eq!(
            p.takers_with(Some("claude"), false, true),
            ["w1", "w2", "here"]
        );
        // NEGATIVE CONTROL: work that stays here (no harness for a worker) names no offline one.
        assert_eq!(p.takers_with(None, false, true), ["here"]);
        p.dir = "/nowhere".into();
        assert!(p.takers(Some("claude"), false).is_empty());
        assert_eq!(
            p.own_checkout_why().unwrap(),
            "this machine has no checkout of /nowhere"
        );
    }

    #[test]
    fn a_workflow_change_goes_where_the_token_may_push_it() {
        let mut p = placer(r#"{"tags":"needs:workflow-scope"}"#);
        p.scope = Box::new(|| false);
        p.t.set("kit", "w1", "claude");
        assert_eq!(p.takers(Some("claude"), false), ["w2"]);
        assert!(p
            .workflow_scope_why("")
            .unwrap()
            .ends_with("and this machine has none"));
        assert!(p
            .workflow_scope_why("w1")
            .unwrap()
            .ends_with("and w1 has none"));
        assert_eq!(p.workflow_scope_why("w2"), None);
        assert_eq!(placer("{}").workflow_scope_why("w1"), None);
    }

    #[test]
    fn only_a_first_machine_of_the_item_s_class_is_offered_ahead() {
        let mut p = placer("{}");
        p.t.roster[2].put("first", v(r#"["trainee"]"#));
        assert!(p.takers(Some("claude"), true).is_empty());
        p.pass.floor = Some(String::new());
        assert_eq!(p.takers(Some("claude"), true), ["w2"]);
    }

    #[test]
    fn a_stacked_item_stays_where_its_pr_s_repo_is() {
        let mut p = placer(r#"{"stacked_on":"ar-1=o/other#49"}"#);
        p.dir = env!("CARGO_MANIFEST_DIR").into();
        assert_eq!(p.own_checkout_why(), None);
        p.holds_pr = Box::new(|pr, _, _| pr != "o/other#49");
        assert_eq!(
            p.own_checkout_why().unwrap(),
            "this machine has no checkout of o/other, whose open PR #49 it is stacked on"
        );
    }

    #[test]
    fn a_machine_is_judged_by_the_cores_busy_not_its_blocked_threads() {
        let mut p = placer("{}");
        // Load 20 is over the 0.7 pace, but 4.0 cores are busy and the 15-min load (3.0) is within it.
        p.t.set("probe", "w1", "20 24 1 60 0 1 55.0 1 2 4.0 3.0");
        assert_eq!(host_share(&p.t, "w1"), 50);
        assert_eq!(p.t.why("w1", 1), None);
        // NEGATIVE CONTROL: cores busy over the pace give no room, and so do blocked threads that
        // have held for 15 minutes (no spike), and a worker that reports no busy reading.
        for probe in [
            "20 24 1 60 0 1 55.0 1 2 30.0 3.0",
            "20 24 1 60 0 1 55.0 1 2 4.0 19.0",
            "20 24 1 60 0 1 55.0 1 2 - 3.0",
            "20 24 1 60 0 1 55.0 1 2",
        ] {
            p.t.set("probe", "w1", probe);
            assert_eq!(host_share(&p.t, "w1"), 0, "{probe}");
            assert!(p.t.why("w1", 1).is_some(), "{probe}");
        }
    }

    #[test]
    fn the_roomiest_machine_takes_it_the_workstation_last() {
        let mut p = placer("{}");
        // Same room, but w2 is busier; then w1 loses a slot's share for each start it took.
        p.t.set("probe", "w2", "9.0 24 1 60 0 1 55.0 1 2");
        assert_eq!(host_share(&p.t, "w1"), 50);
        assert_eq!(p.place(Some("claude"), false).unwrap(), "w1");
        p.t.set("taken", "w1", "3");
        assert_eq!(host_share(&p.t, "w1"), 12);
        assert_eq!(p.place(Some("claude"), false).unwrap(), "w2");
        p.t.roster[2].put("local", Value::Bool(true));
        assert_eq!(p.place(Some("claude"), false).unwrap(), "w1");
        // A machine it was OOM-killed on, and one with no free worktree slot, are passed over.
        p.it = v(r#"{"oom":"w1"}"#);
        assert_eq!(p.place(Some("claude"), false).unwrap(), "w2");
        p.t.set("slot_full", "w2", "/r/dot\n");
        assert_eq!(p.place(Some("claude"), false), None);
        p.t.set("slot_full", "w2", "/r/do\n");
        assert_eq!(p.place(Some("claude"), false).unwrap(), "w2");
    }

    #[test]
    fn a_start_moves_off_a_machine_that_does_not_run_its_harness() {
        let p = placer("{}");
        let v1 = cands(&[("codex", "sol", 0.0), ("claude", "", 0.0)]);
        let got = p.route_place(&v1, "");
        assert_eq!(
            (
                got.rc,
                got.harness.as_str(),
                got.model.as_str(),
                got.host.as_str()
            ),
            (0, "codex", "sol", "w1")
        );
        assert_eq!(got.why, "claude: no account has room");
        // Where it was placed keeps it when that machine runs it.
        assert_eq!(p.route_place(&v1, "w2").host, "w2");
        // No machine with room: the miss is named beside route's own refusals.
        let mut p = placer("{}");
        p.t.set("harn", "w1", "");
        p.t.set("harn", "w2", "");
        let got = p.route_place(&v1, "w1");
        assert_eq!((got.rc, got.harness.as_str()), (1, ""));
        assert_eq!(got.why, "claude: no account has room; codex: placed on w1, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)");
        // NEGATIVE CONTROL: a red stays here, though w1 runs codex.
        let red = placer(r#"{"tags":"red"}"#).route_place(&v1, "");
        assert_eq!(red.why, "claude: no account has room; codex: this start is here, and this machine does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)");
        // route's own refusal is passed on with its rc.
        assert_eq!(placer("{}").route_place(&Value::Null, "").rc, 2);
    }

    #[test]
    fn an_item_no_worker_could_ever_take_is_named_by_project_and_reason() {
        let mut p = placer("{}");
        for (row, repo) in [(1, "/r/dot"), (2, "/r/dot")] {
            p.t.roster[row].put("repos", v(&format!(r#"["{repo}"]"#)));
        }
        let item = |more: &str| v(&format!(r#"{{"project":"p","state":"queued"{more}}}"#));
        let ask = |p: &mut Placer, more: &str, dir: &str| {
            p.it = item(more);
            p.dir = dir.into();
            p.gap().unwrap_or_default()
        };
        assert_eq!(ask(&mut p, "", "/r/dot"), "");
        assert_eq!(ask(&mut p, r#","tags":"red""#, "/r/none"), "");
        assert_eq!(ask(&mut p, "", ""), "");
        assert_eq!(ask(&mut p, "", "/r/none"), "no worker clones /r/none");
        assert_eq!(
            ask(&mut p, r#","agent":"glm","model":"m""#, "/r/dot"),
            "no worker runs glm ready"
        );
        p.t.set("missing", "w1", "/r/dot");
        assert_eq!(ask(&mut p, "", "/r/dot"), "");
        p.t.set("missing", "w2", "/r/dot");
        assert_eq!(
            ask(&mut p, "", "/r/dot"),
            "w1 w2 lists /r/dot but has no checkout there (its probe); run the fleet-worker play"
        );
        for w in ["w1", "w2"] {
            p.t.set("missing", w, "");
            p.t.set("kit", w, "claude");
        }
        assert!(ask(&mut p, r#","tags":"needs:workflow-scope""#, "/r/dot")
            .starts_with("held for the workflow scope"));
        // A project that maps no repo names none.
        assert!(p.unplaced(vec![item("")]).is_empty());
    }

    #[test]
    fn unplaced_counts_each_project_and_reason_heavy_and_plan_items_too() {
        let mut p = placer("{}");
        p.router.gate.projects = v(r#"{"paths":{"/r/game":"game","/r/site":"site"}}"#);
        for row in [1, 2] {
            p.t.roster[row].put("repos", v(r#"["/r/game"]"#));
        }
        let item = |project: &str, more: &str| {
            v(&format!(
                r#"{{"project":"{project}","state":"queued"{more}}}"#
            ))
        };
        // 2026-11-19: a worker sat idle while the work was in repos it had not cloned. A heavy and a
        // plan item are placeable (ar-2891), so that is their gap too; the game item is no gap.
        let queue = vec![
            item("game", ""),
            item("site", ""),
            item("site", ""),
            item("site", r#","weight":"heavy""#),
            item("site", r#","plan":"p.md""#),
        ];
        assert_eq!(
            p.unplaced(queue),
            ["unplaceable: site, 4 queued items: no worker clones /r/site"]
        );
        assert_eq!(
            p.unplaced(vec![item("game", r#","agent":"glm","model":"m""#)]),
            ["unplaceable: game, 1 queued item: no worker runs glm ready"]
        );
        // ar-9058: with no worker listing ghwf, the workflow scope is named, not the harness.
        for w in ["w1", "w2"] {
            p.t.set("kit", w, "claude");
        }
        let wf = || vec![item("game", r#","tags":"needs:workflow-scope""#)];
        assert_eq!(p.unplaced(wf()), ["unplaceable: game, 1 queued item: held for the workflow scope (needs:workflow-scope): no worker lists ghwf in its kit; run gh auth refresh -s workflow on a worker that takes game"]);
        // NEGATIVE CONTROL: a worker whose kit lists ghwf takes it.
        p.t.set("kit", "w1", "claude codex opencode srt ghwf");
        assert!(p.unplaced(wf()).is_empty());
    }

    #[test]
    fn a_room_fits_the_starts_its_machines_take_now_and_no_item_that_stays_here() {
        let item = |more: &str| v(&format!(r#"{{"project":"p","state":"queued"{more}}}"#));
        let fits = |items: &[Value], room, own: &str| {
            let mut p = placer("{}");
            // A checkout this machine has, which the workers list too.
            p.router.gate.projects = v(r#"{"paths":{"/":"p"}}"#);
            for row in &mut p.t.roster {
                row.put("repos", v(r#"["/"]"#));
            }
            p.t.set("var", "units_free", own);
            p.fits(items, room)
        };
        let free: i64 = ["w1", "w2"].iter().map(|w| placer("{}").t.free(w)).sum();
        let plain = vec![item(""); free as usize + 4];
        // This machine's units and each worker's free ones, up to room.
        assert_eq!(fits(&plain, 99, "2"), free + 2);
        assert_eq!(fits(&plain, 3, "2"), 3);
        assert_eq!(fits(&plain, 0, "2"), 0);
        // An item that starts here alone gets no start from a worker's free unit (ar-4935).
        let here = vec![item(r#","tags":"cloud-ok""#); 4];
        assert_eq!(fits(&here, 99, "0"), 0);
        assert_eq!(fits(&here, 99, "1"), 1);
        // A stack on a PR of its own repo takes a worker's unit like any item (ar-11821).
        let stacked = vec![item(r#","stacked_on":"o/r#1""#); free as usize + 4];
        assert_eq!(fits(&stacked, 99, "0"), free);
        // A heavy item takes two units.
        let heavy = vec![item(r#","weight":"heavy","tags":"cloud-ok""#); 4];
        assert_eq!(fits(&heavy, 99, "3"), 1);
    }

    #[test]
    fn a_held_a_running_and_a_job_item_are_not_runnable() {
        let queue = json::values(
            r#"{"slug":"a","state":"queued"}{"slug":"b","state":"queued","hold":"x"}{"slug":"c","state":"running"}{"slug":"d","state":"queued","mode":"job"}"#,
        );
        let left = runnable(queue);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].str_at("slug"), "a");
    }
}
