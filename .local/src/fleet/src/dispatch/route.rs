//! Which harnesses may take an item, cheapest first (route), and the machine a start of it lands on
//! (host_takers, place_host, route_place). Every check a harness is refused by is refuse.rs's; the
//! machines are place.rs's table. Placement is one rule for every start: cost picks the harness, then
//! the roomiest machine that runs it takes the start.
//!
//! Its `fleet-dispatch store` ops, each with the machine table and the item (`var item`) on stdin and
//! the pass's settings in the environment (place_store in hosts.sh writes both):
//! host-agent                   the harness a start of the item runs, which a worker must run; nothing when it stays here by design
//! host-takers [--first 1]      the machines provisioned for the item, a line each, in the inventory's order
//! place-host [--first 1]       the one of them with the most free room that takes it now; exit 1 with none
//! own-checkout-why             why this machine cannot cut the item's worktree, or nothing
//! workflow-scope-why --host H  why machine H (empty: here) cannot push the item's workflow change, or nothing
//! route-place [--verdict V] [--host H]
//!     `<rc> NUL <harness> NUL <model> NUL <host> NUL <why> NUL <gateway read> NUL <why the gateway is down> NUL`:
//!     the first candidate a machine runs, on H (where the pick put it, empty for here) or moved off it
//! unplaced                     a line for each project and reason no worker could take its queued items (`var queue`, not `var item`)

use super::held::lane_cached;
use super::lease::{Lease, Ties};
use super::mem::plural;
use super::op::{line, lines, Ops};
use super::pace::{has_tag, num};
use super::place::Table;
use super::refuse::{agent, is_canary, pinned, project, verdict, Refuse};
use super::{key_text, sys, trainee, worker};
use crate::ask::sys::{run, Opt};
use crate::call::{say, Call};
use crate::clock;
use crate::json::{self, Value};
use crate::queue::hold::has_word;
use crate::sandbox::cksum;
use agent_core::forge::remote;
use std::collections::BTreeMap;
use std::path::Path;

/// The fit a trainee pair is offered at, ahead of every other (trainee.rs offer).
const TRAINEE_FIT: f64 = -1.0; // mechanism: a real fit is never below 0, so this sorts first
/// What a source or account with no rank sorts at: last.
const UNRANKED: f64 = 1e9; // mechanism: past any rank, so it sorts last
/// What a `local` machine's share loses, so it ranks below every other.
const LOCAL_LAST: i64 = 1000; // mechanism: a share is at most 100

/// Everything a placement reads.
struct Placer {
    r: Refuse,
    t: Table,
    lease: Lease,
    it: Value,
    slug: String,
    dir: String,
    /// The trainee floor's own start, and the harness it chose.
    trainee: bool,
    trainee_on: String,
    claude_full: bool,
    /// model-lane's run log.
    runs: String,
    /// The day's verdict cached for the item, null for none, and that read by slug (lane_cached).
    cached: Value,
    lanes: Box<dyn Fn(&str) -> Value>,
    /// Whether this machine's gh token holds the workflow scope.
    scope: Box<dyn Fn() -> bool>,
    /// Whether this machine holds a checkout an open PR's worktree can be cut from.
    holds_pr: Box<dyn Fn(&str, &str, &str) -> bool>,
}

/// route's answer: the harnesses the item may take, in order, or why there is none.
#[derive(Debug, PartialEq)]
struct Routed {
    /// 2 when claude was the one harness to try, 1 when others were too.
    rc: i32,
    cands: Vec<(String, String)>,
    why: String,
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

/// Whether `dir`, or the checkout of its own repo, holds an open PR's commits (`<owner>/<repo>#<N>`).
/// By name alone, as pr_dir trusts a checkout (ar-6805): a remote under another name (a renamed repo)
/// holds the item until the map names its checkout, and a dir with no remote URL counts as holding
/// it, so it moves nothing it cannot tell apart. Why: a validate item stacked on a repo no machine
/// had cloned was cut in ~/.dotfiles, where wt found no such commit, and failed every pass (ar-9037).
fn holds_pr(pr: &str, project: &str, dir: &str) -> bool {
    if !sys::pr_dir(pr, project).is_empty() {
        return true;
    }
    let named = pr.split_once('/').and_then(|(owner, rest)| {
        let (repo, n) = rest.split_once('#')?;
        let whole = !owner.is_empty() && !repo.is_empty() && !repo.contains('/');
        (whole && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(repo)
    });
    let Some(repo) = named else {
        return true;
    };
    let names = remote::git(dir, &["remote"]).unwrap_or_default();
    let mut urls = names
        .split_whitespace()
        .filter_map(|r| remote::git(dir, &["remote", "get-url", r]))
        .filter(|u| !u.trim().is_empty())
        .peekable();
    urls.peek().is_none()
        || urls.any(|u| {
            let full = remote::url_repo(u.trim()).to_lowercase();
            full.rsplit('/').next() == Some(&repo.to_lowercase())
        })
}

/// The free share of a machine, a whole percent: the lesser of its memory's and the pace's CPU
/// headroom (the pace on its cores less its load, the cores its pods book and `starts` not yet in
/// its load) over that capacity. A machine is as full as its fullest resource.
fn room_share(mem: i64, load: f64, cores: f64, booked: f64, starts: i64, t: &Table) -> i64 {
    let cap = cores * num(&t.knobs.max_load);
    let cpu = if cap > 0.0 {
        (cap - load - booked - starts as f64 * num(&t.knobs.start_load)) * 100.0 / cap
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
    let (load, cores) = (f.next().unwrap_or("0"), f.next().unwrap_or("1"));
    let word = |n| t.room_word(name, n).parse::<i64>().unwrap_or(0);
    let (slots, young, free) = (word(0), word(1), t.free(name));
    let share = if slots > 0 {
        word(2) * free / slots
    } else {
        word(2)
    };
    let cores = t.agent_cores(name).map_or(num(cores), |n| n as f64);
    let booked = t.booking(name).0.f();
    room_share(share, num(load), cores, booked, young + slots - free, t)
}

impl Placer {
    fn load(c: &Call) -> Result<Placer, String> {
        let var = |k: &str| sys::var(k).unwrap_or_default();
        let read = |p: &str| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
        let (r, t) = (Refuse::load()?, Table::load(c)?);
        let it = json::parse(t.var("item").trim()).unwrap_or(Value::Null);
        let now = clock::now();
        let day = clock::local_day(now);
        let lanes = read(&var("LANE_CACHE")).unwrap_or_default();
        let ttl = num(&var("LANE_FALLBACK_TTL"));
        let mut p = Placer {
            lanes: Box::new(move |slug| lane_cached(&lanes, slug, (&day, now as f64, ttl))),
            lease: Lease::load(),
            trainee: var("TRAINEE_PASS") == "1",
            trainee_on: var("TRAINEE_HARNESS"),
            claude_full: !matches!(var("CLAUDE_FULL").as_str(), "" | "0"),
            runs: read(&sys::lane_log("DISPATCH_LANE_RUNS", "runs.jsonl")).unwrap_or_default(),
            scope: Box::new(worker::workflow_scope_held),
            holds_pr: Box::new(holds_pr),
            r,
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
    fn take(&mut self, it: Value) {
        self.slug = key_text(&it, "slug");
        self.dir = self.r.gate.repo_path(&project(&it));
        self.cached = (self.lanes)(&self.slug);
        self.it = it;
    }

    /// The rank of a candidate's account (claude's, the one acct_room picked) or of its source.
    fn rank(&self, h: &str) -> f64 {
        let (list, key, want) = if h == "claude" {
            ("accounts", "dir", self.r.acct_dir.clone())
        } else {
            ("sources", "name", self.r.source(h))
        };
        let rows = self.r.rooms.at(list).items();
        let mine = rows.iter().find(|a| a.at(key).as_str() == Some(&want));
        let rank = mine.and_then(|a| a.at("rank").as_f64());
        rank.unwrap_or(UNRANKED)
    }

    /// The candidates to try, in order: the item's pin, else a trainee row's trainees ahead of the
    /// verdict's own, else claude; by fit, then by rank. With no readable map or room list claude is
    /// the one harness a start could launch.
    fn candidates(&self, verdict: &Value) -> Value {
        let one = |h: String, m: String| {
            Value::Arr(vec![Value::obj(vec![
                ("harness", Value::Str(h)),
                ("model", Value::Str(m)),
                ("fit", Value::Num(0.0)),
            ])])
        };
        if pinned(&self.it) {
            return one(agent(&self.it), key_text(&self.it, "model"));
        }
        let own = verdict.at("candidates");
        let cands = if own.items().is_empty() {
            one("claude".into(), String::new())
        } else {
            own.clone()
        };
        if self.r.gate.why(&self.it, None).is_some() {
            return cands;
        }
        // A trainee row offers one model per harness ahead of every other fit, so a trainee takes it
        // whenever its source has room, the Claude hold or not (ar-10652).
        let n = i64::from(cksum(format!("{}\n", self.slug).as_bytes()));
        let hs = self.r.map.at("harnesses");
        trainee::offer(&self.r.gate.conf, hs, verdict, &self.runs, n, &cands)
    }

    /// The harnesses the item may take. Each refused one is named in `why`, so a skipped item says
    /// what would have to change.
    fn route(&self, verdict: &Value) -> Routed {
        let mut cands = self.candidates(verdict);
        if self.trainee {
            let mine = |c: &&Value| {
                c.at("fit").as_f64() == Some(TRAINEE_FIT)
                    && c.at("harness").as_str() == Some(&self.trainee_on)
            };
            cands = Value::Arr(cands.items().iter().filter(mine).cloned().collect());
            if cands.items().is_empty() {
                let on = match self.trainee_on.as_str() {
                    "" => "a trainee",
                    h => h,
                };
                return Routed {
                    rc: 1,
                    cands: vec![],
                    why: format!("the trainee floor starts {on} as a trainee only, and it is none for this item"),
                };
            }
        }
        let listed = matches!(self.r.map, Value::Obj(_)) && matches!(self.r.rooms, Value::Obj(_));
        let mut order: Vec<(f64, f64, String, String)> = cands
            .items()
            .iter()
            .map(|c| (c, key_text(c, "harness")))
            .filter(|(_, h)| listed || h == "claude")
            .map(|(c, h)| {
                let fit = c.at("fit").as_f64().unwrap_or(f64::NEG_INFINITY);
                (fit, self.rank(&h), h, key_text(c, "model"))
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let (mut ok, mut why) = (vec![], vec![]);
        for (_, _, h, m) in order {
            match self.refused(&h, &m, verdict) {
                Some(w) => why.push(format!("{h}: {w}")),
                None if h == "claude" => ok.push((h, String::new())),
                None => ok.push((h, m)),
            }
        }
        let rc = if !ok.is_empty() {
            0
        } else if !self.trainee && super::launch::claude_only(&cands) {
            2
        } else {
            1
        };
        Routed {
            rc,
            cands: ok,
            why: why.join("; "),
        }
    }

    /// Why one candidate may not take the item, the first of its checks.
    fn refused(&self, h: &str, m: &str, verdict: &Value) -> Option<String> {
        let (r, it) = (&self.r, &self.it);
        if h == "claude" {
            return if self.claude_full {
                Some("the Claude pace target is full".into())
            } else {
                (!r.acct_ok).then(|| "no account has room".into())
            };
        }
        let src = r.source(h);
        if src.is_empty() {
            return Some(format!("no source in {}", r.file));
        }
        if let Some(down) = r.spends_gateway(h).then(|| r.gateway_down()).flatten() {
            return Some(down.into());
        }
        let held = r
            .project_why(h, &project(it))
            .or_else(|| r.tier_why(h, it))
            .or_else(|| r.sandboxed(h).then(|| r.sandbox_why(it, h, m, verdict))?);
        if held.is_some() {
            return held;
        }
        if m.is_empty() {
            return Some("the item names no model: for it".into());
        }
        if !r.takes_plan(h) && it.at("mode").as_str() == Some("plan") {
            return Some("runs headless and cannot resume, and this is a plan item".into());
        }
        if r.headless(h) {
            match r.excluded(it) {
                Ok(None) => {}
                Ok(Some(kind)) => {
                    return Some(format!(
                        "runs headless, and this is {kind} work (excluded in {})",
                        r.matrix_file
                    ))
                }
                Err(()) => {
                    return Some(format!(
                        "runs headless, and the exclusion list {} is unreadable or has a bad match",
                        r.matrix_file
                    ))
                }
            }
        }
        let (tier, pin) = (r.tier(it), pinned(it));
        r.needs_why(h, it, tier, pin)
            .or_else(|| (!pin && r.metered(h)).then(|| self.metered_why(h, m, tier, verdict))?)
            .or_else(|| r.source_held_why(h, m, &src))
    }

    /// Why a pay-per-use harness does not take it: it is overflow for a class it earned.
    fn metered_why(&self, h: &str, m: &str, tier: u8, verdict: &Value) -> Option<String> {
        let pair = format!("{h}:{m}");
        let is = |v: &Value| v.as_str() == Some(&pair);
        let earned = is(verdict.at("trial"))
            || verdict.at("promoted").items().iter().any(is)
            || verdict.at("direct").items().iter().any(is);
        if !earned {
            Some(
                "pay-per-use, so it takes only a class it was promoted for or its trial pick"
                    .into(),
            )
        } else if self.r.acct_ok {
            Some("pay-per-use, and an account has room".into())
        } else {
            (tier > 1)
                .then(|| format!("pay-per-use takes tier-1 work only, and this is tier {tier}"))
        }
    }

    /// The harness a start of the item runs, which a worker must run; none when only this machine
    /// takes it, by design: a red (its watch state, runner logs and units are here), a cloud-ok or
    /// trainee-batch tag, a stack on an open PR (only a worktree here builds on it), a thread it
    /// resumes here, or an item tied to a lease that this machine holds or no machine is known to.
    /// A heavy item and a plan item go to a worker too. The caller's own answer, when it read one,
    /// comes as the variables `agent_read` and `agent`.
    fn host_agent(&self) -> Option<String> {
        if self.t.var("agent_read") == "1" {
            return Some(self.t.var("agent").to_string()).filter(|a| !a.is_empty());
        }
        let it = &self.it;
        let tied = !self.lease.ties(it).causes.is_empty();
        if tied && self.lease.host(it).unwrap_or_default().is_empty() {
            return None;
        }
        // A red stays here, unless another machine holds the lease it needs: its session found it
        // cannot fix the red here, and nowhere else may start it (ar-4554).
        if !tied && has_tag(it, "red")
            || !key_text(it, "stacked_on").is_empty()
            || has_tag(it, "cloud-ok")
            || has_tag(it, "trainee-batch")
        {
            return None;
        }
        let on = if self.trainee && !self.trainee_on.is_empty() {
            self.trainee_on.clone()
        } else {
            let first = self.route(&self.cached).cands.into_iter().next();
            first.map_or_else(|| agent(it), |(h, _)| h)
        };
        self.r.resume_thread(it, &on).is_none().then_some(on)
    }

    /// Why this machine cannot cut the item's worktree: no checkout at the repo its project maps, or
    /// none of the open PR's repo it is stacked on. A project that maps none is start_fresh's to
    /// refuse. The disk, not the roster: razer-laptop held the lease with no unity-core clone and
    /// each pass started one there, 60 failed runs in two days (ar-7614).
    fn own_checkout_why(&self) -> Option<String> {
        let dir = &self.dir;
        if dir.is_empty() {
            return None;
        }
        if !Path::new(dir).is_dir() {
            return Some(format!("this machine has no checkout of {dir}"));
        }
        let on = key_text(&self.it, "stacked_on");
        let pr = on.split_once('=').map_or(on.as_str(), |(_, r)| r);
        if pr.is_empty() || (self.holds_pr)(pr, &project(&self.it), dir) {
            return None;
        }
        let (repo, n) = sys::split_ref(pr);
        Some(format!(
            "this machine has no checkout of {repo}, whose open PR #{n} it is stacked on"
        ))
    }

    /// Why a machine (empty: this one) cannot push the item's change: it is tagged
    /// needs:workflow-scope and the machine's gh token lacks that scope, `ghwf` in a worker's kit.
    fn workflow_scope_why(&self, host: &str) -> Option<String> {
        if !has_tag(&self.it, "needs:workflow-scope") {
            return None;
        }
        let holds = if host.is_empty() {
            (self.scope)()
        } else if let Some(kit) = self.t.get("kit", host) {
            has_word(kit, "ghwf")
        } else {
            let ssh = crate::hosts::host_run();
            let r = run(&[&ssh, host, "fleet-dispatch", "kit"], &Opt::quiet());
            r.ok() && has_word(&r.out, "ghwf")
        };
        let at = if host.is_empty() {
            "this machine"
        } else {
            host
        };
        (!holds).then(|| format!("its work may change .github/workflows (needs:workflow-scope), which only a host whose gh token holds the workflow scope can push to, and {at} has none"))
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
    /// item: its own canary, or a trainee floor start.
    fn takers(&self, agent: Option<&str>, first: bool) -> Vec<String> {
        let (t, me) = (&self.t, &self.t.me);
        let classes = self.first_classes();
        if first && classes.is_empty() {
            return vec![];
        }
        let ties = self.lease.ties(&self.it);
        let holder = match ties.causes.is_empty() {
            true => String::new(),
            false => self.lease.host(&self.it).unwrap_or_default(),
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
                        && agent.is_some_and(|a| self.worker_takes(row, a))
                }
            })
            .map(|row| row.str_at("name").to_string())
            .collect()
    }

    /// The classes a roster row's `first` may name that the item is of.
    fn first_classes(&self) -> Vec<&'static str> {
        let of = [("canary", is_canary(&self.it)), ("trainee", self.trainee)];
        of.iter().filter(|(_, is)| *is).map(|(c, _)| *c).collect()
    }

    /// Whether this machine may take the item: it has a checkout here, a harness it runs (it alone
    /// takes a start that names none), and no lease or token scope that holds the item off it.
    fn own_takes(&self, ties: &Ties, agent: Option<&str>) -> bool {
        agent.is_none_or(|a| self.t.own_runs(a))
            && (ties.causes.is_empty() || self.lease.why(ties, "").is_none())
            && self.workflow_scope_why("").is_none()
            && self.own_checkout_why().is_none()
    }

    /// Whether a worker may take the item: the roster lists its repo there, it has cloned it, it runs
    /// the harness, and its token holds the scope the item needs.
    fn worker_takes(&self, row: &Value, agent: &str) -> bool {
        let name = row.str_at("name");
        let repos = row.at("repos").items();
        !self.dir.is_empty()
            && repos.iter().any(|d| d.as_str() == Some(&self.dir))
            && self.t.runs(name, agent)
            && !self.lacks_clone(name)
            && (!has_tag(&self.it, "needs:workflow-scope")
                || has_word(self.t.get("kit", name).unwrap_or(""), "ghwf"))
    }

    /// The taker with the most free room that takes the item's run units now, the first in the
    /// inventory's order on a tie; none when no machine takes it. Passed over: a machine an earlier
    /// run of the item was OOM-killed on (`oom:`, ar-9741), and one this pass found no free worktree
    /// slot on (`slot_full`). A `local` machine (the workstation) ranks below every other, whichever
    /// machine holds the lease, and `first` never names it: it runs the human's sessions, and it was
    /// the roomiest worker and took 211 of 580 starts in three days (ar-7609).
    fn place(&self, agent: Option<&str>, first: bool) -> Option<String> {
        let t = &self.t;
        let need = i64::from(super::startrows::item_units(&self.it));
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
        let routed = self.route(verdict);
        if routed.rc != 0 {
            return Placed {
                rc: routed.rc,
                why: routed.why,
                ..Placed::default()
            };
        }
        let movable = t.workers().next().is_some()
            && !self.trainee
            && (!at.is_empty() || self.host_agent().is_some());
        let from = match (at, t.me.as_str()) {
            ("", "") => "this machine",
            ("", me) => me,
            (at, _) => at,
        };
        let (slug, mut whys) = (&self.slug, vec![]);
        for (h, m) in routed.cands {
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
            if movable && self.r.resume_thread(&self.it, &h).is_none() {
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
        let lists = |r: &&Value| {
            r.at("repos")
                .items()
                .iter()
                .any(|d| d.as_str() == Some(dir))
        };
        let rows = self.t.roster.iter().filter(lists);
        let on: Vec<String> = rows
            .map(|r| r.str_at("name").to_string())
            .filter(|n| *n != self.t.me)
            .collect();
        let ghwf = |n: &String| has_word(self.t.get("kit", n).unwrap_or(""), "ghwf");
        Some(if on.is_empty() {
            format!("no worker clones {dir}")
        } else if on.iter().all(|n| self.lacks_clone(n)) {
            format!(
                "{} lists {dir} but has no checkout there (its probe); run the fleet-worker play",
                on.join(" ")
            )
        } else if has_tag(&self.it, "needs:workflow-scope") && !on.iter().any(ghwf) {
            format!("held for the workflow scope (needs:workflow-scope): no worker lists ghwf in its kit; run gh auth refresh -s workflow on a worker that takes {}", project(&self.it))
        } else {
            format!("no worker runs {agent} ready")
        })
    }

    /// `gap` over the queued items, one line for each project and reason.
    fn unplaced(&mut self, queue: Vec<Value>) -> Vec<String> {
        let mut gaps: BTreeMap<(String, String), i64> = BTreeMap::new();
        for it in queue.into_iter().filter(|i| i.str_at("state") == "queued") {
            self.take(it);
            if let Some(why) = self.gap() {
                *gaps.entry((project(&self.it), why)).or_default() += 1;
            }
        }
        let one = |((p, why), n): (&(String, String), &i64)| {
            format!("unplaceable: {p}, {n} queued item{}: {why}", plural(*n))
        };
        gaps.iter().map(one).collect()
    }
}

fn first(c: &Call) -> bool {
    c.flag("--first") == Some("1")
}

pub(crate) const OPS: &Ops = &[
    ("host-agent", &[], 0, |c| {
        Ok(line(Placer::load(c)?.host_agent()))
    }),
    ("host-takers", &["--first"], 0, |c| {
        let p = Placer::load(c)?;
        lines(p.takers(p.host_agent().as_deref(), first(c)))
    }),
    ("place-host", &["--first"], 0, |c| {
        let p = Placer::load(c)?;
        let host = p.place(p.host_agent().as_deref(), first(c));
        let rc = i32::from(host.is_none());
        line(host);
        Ok(rc)
    }),
    ("own-checkout-why", &[], 0, |c| {
        Ok(line(Placer::load(c)?.own_checkout_why()))
    }),
    ("workflow-scope-why", &["--host"], 0, |c| {
        let host = c.flag("--host").unwrap_or("");
        Ok(line(Placer::load(c)?.workflow_scope_why(host)))
    }),
    ("route-place", &["--verdict", "--host"], 0, |c| {
        let p = Placer::load(c)?;
        let got = p.route_place(&verdict(c), c.flag("--host").unwrap_or(""));
        let gateway = p.r.gateway.get();
        let down = gateway.and_then(|g| g.as_deref()).unwrap_or("");
        let read = i32::from(gateway.is_some());
        let Placed {
            rc,
            harness,
            model,
            host,
            why,
        } = got;
        print!("{rc}\0{harness}\0{model}\0{host}\0{why}\0{read}\0{down}\0");
        Ok(0)
    }),
    ("unplaced", &[], 0, |c| {
        let mut p = Placer::load(c)?;
        let queue = json::values(p.t.var("queue"));
        lines(p.unplaced(queue))
    }),
];

#[cfg(test)]
mod tests {
    use super::super::place::tests::table;
    use super::super::refuse::tests::{refuse, v};
    use super::*;

    /// A placement of `item` with place.rs's table (this machine `here` runs claude; `w1` and `w2`
    /// run codex too) over refuse.rs's map, its project cloned at /r/dot.
    fn placer(item: &str) -> Placer {
        let mut t = table();
        for w in ["w1", "w2"] {
            t.set("harn", w, "codex");
        }
        Placer {
            r: refuse(),
            t,
            lease: Lease::held_by(Some("")),
            it: v(item),
            slug: "fix-menu".into(),
            dir: "/r/dot".into(),
            trainee: false,
            trainee_on: String::new(),
            claude_full: false,
            runs: String::new(),
            cached: Value::Null,
            lanes: Box::new(|_| Value::Null),
            scope: Box::new(|| true),
            holds_pr: Box::new(|_, _, _| true),
        }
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

    fn picked(r: &Routed) -> String {
        let pair = |(h, m): &(String, String)| format!("{h} {m}");
        r.cands.iter().map(pair).collect::<Vec<_>>().join(",")
    }

    #[test]
    fn candidates_go_by_fit_then_rank_and_each_refusal_is_named() {
        let mut p = placer(r#"{"project":"game"}"#);
        let both = cands(&[("claude", "sonnet", 0.0), ("codex", "sol", 0.0)]);
        let got = p.route(&both);
        assert_eq!((got.rc, picked(&got).as_str()), (0, "codex sol"));
        assert_eq!(got.why, "claude: no account has room");
        p.r.acct_ok = true;
        assert_eq!(picked(&p.route(&both)), "codex sol,claude ");
        let fit = cands(&[("codex", "sol", 1.0), ("claude", "sonnet", 0.0)]);
        assert_eq!(picked(&p.route(&fit)), "claude ,codex sol");
        p.claude_full = true;
        assert_eq!(p.route(&both).why, "claude: the Claude pace target is full");
        // No verdict is claude alone, which only an account can take: rc 2.
        let none = p.route(&Value::Null);
        assert_eq!((none.rc, none.cands.len()), (2, 0));
        assert_eq!(p.route(&cands(&[("codex", "", 0.0)])).rc, 1);
    }

    #[test]
    fn no_readable_map_or_rooms_leaves_claude_the_one_harness() {
        let both = cands(&[("codex", "sol", 0.0), ("claude", "", 0.0)]);
        let mut p = placer("{}");
        p.r.acct_ok = true;
        p.r.rooms = Value::Null;
        assert_eq!(picked(&p.route(&both)), "claude ");
        let mut p = placer("{}");
        p.r.acct_ok = true;
        p.r.map = Value::Null;
        assert_eq!(picked(&p.route(&both)), "claude ");
    }

    #[test]
    fn a_pin_beats_the_verdict_but_not_the_exclusions() {
        let p = placer(r#"{"agent":"codex","model":"sol","title":"fix it"}"#);
        assert_eq!(
            picked(&p.route(&cands(&[("claude", "", 0.0)]))),
            "codex sol"
        );
        let p = placer(r#"{"agent":"codex","model":"sol","title":"deploy it"}"#);
        assert_eq!(
            p.route(&Value::Null).why,
            "codex: runs headless, and this is deploy work (excluded in matrix.json)"
        );
        let mut p = placer(r#"{"agent":"codex","model":"sol","title":"fix it"}"#);
        p.r.matrix = Value::Null;
        assert_eq!(p.r.excluded(&p.it), Err(()));
        assert_eq!(p.route(&Value::Null).rc, 1);
        let p = placer(r#"{"agent":"codex"}"#);
        assert_eq!(
            p.route(&Value::Null).why,
            "codex: the item names no model: for it"
        );
    }

    #[test]
    fn a_pay_per_use_harness_is_overflow_for_a_class_it_earned() {
        let why = |item: &str, verdict: &str, acct: bool| {
            let mut p = placer(item);
            p.r.acct_ok = acct;
            let mut verdict = v(verdict);
            verdict.put(
                "candidates",
                v(r#"[{"harness":"paid","model":"glm","fit":0}]"#),
            );
            p.route(&verdict).why
        };
        let earned = r#"{"promoted":["paid:glm"]}"#;
        assert_eq!(
            why("{}", "{}", false),
            "paid: pay-per-use, so it takes only a class it was promoted for or its trial pick"
        );
        assert_eq!(why("{}", earned, false), "");
        assert_eq!(why("{}", r#"{"trial":"paid:glm"}"#, false), "");
        assert_eq!(
            why("{}", earned, true),
            "paid: pay-per-use, and an account has room"
        );
        assert_eq!(
            why(r#"{"tags":"tier2"}"#, earned, false),
            "paid: pay-per-use takes tier-1 work only, and this is tier 2"
        );
        // A pin is the human's pairing.
        assert_eq!(
            why(
                r#"{"tags":"tier2","agent":"paid","model":"glm"}"#,
                "{}",
                true
            ),
            ""
        );
    }

    #[test]
    fn a_gateway_harness_waits_on_the_gateway_and_one_with_no_source_is_refused() {
        let mut p = placer("{}");
        p.r.gateway = std::cell::OnceCell::from(Some("the cluster is red".into()));
        let got = p.route(&cands(&[("glm", "m", 0.0), ("gone", "m", 0.0)]));
        assert_eq!(
            got.why,
            "glm: the cluster is red; gone: no source in map.json"
        );
    }

    #[test]
    fn a_floor_start_takes_the_floor_s_harness_as_a_trainee_only() {
        let mut p = placer(r#"{"project":"game"}"#);
        p.trainee = true;
        p.trainee_on = "box".into();
        let got = p.route(&cands(&[("box", "glm", 0.0), ("claude", "", 0.0)]));
        assert_eq!(got.rc, 1);
        assert_eq!(
            got.why,
            "the trainee floor starts box as a trainee only, and it is none for this item"
        );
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
            r#"{"stacked_on":"x=o/r#1"}"#,
            r#"{"title":"kubectl get pods"}"#,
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
        // The caller's own answer is not asked again.
        let mut p = placer("{}");
        p.t.set("var", "agent_read", "1");
        assert_eq!(p.host_agent(), None);
        p.t.set("var", "agent", "codex");
        assert_eq!(p.host_agent(), Some("codex".into()));
        // The cached verdict routes it.
        let mut p = placer("{}");
        p.cached = cands(&[("codex", "sol", 0.0)]);
        assert_eq!(p.host_agent(), Some("codex".into()));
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
        let mut p = placer(r#"{"from":"canary"}"#);
        p.t.roster[2].put("first", v(r#"["canary"]"#));
        assert_eq!(p.takers(Some("claude"), true), ["w2"]);
        p.it = v("{}");
        assert!(p.takers(Some("claude"), true).is_empty());
        p.trainee = true;
        assert!(p.takers(Some("claude"), true).is_empty());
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
}
