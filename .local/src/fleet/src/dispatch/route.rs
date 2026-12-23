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

use super::held::lane_cached;
use super::lease::Lease;
use super::op::{line, lines, Ops};
use super::pace::{has_tag, num};
use super::place::{has_word, Table};
use super::refuse::{agent, is_canary, pinned, project, verdict, Refuse};
use super::{key_text, sys, trainee, worker};
use crate::ask::sys::{run, Opt};
use crate::call::{say, Call};
use crate::clock;
use crate::json::{self, Value};
use crate::sandbox::cksum;
use agent_core::forge::remote;
use std::path::Path;

/// The fit a trainee pair is offered at, ahead of every other (trainee.rs offer).
const TRAINEE_FIT: f64 = -1.0;
/// What a source or account with no rank sorts at: last.
const UNRANKED: f64 = 1e9;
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
    /// The day's verdict cached for the item (lane_cached), null for none.
    cached: Value,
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
        let slug = key_text(&it, "slug");
        let now = clock::now();
        let day = clock::local_day(now);
        let lanes = read(&var("LANE_CACHE")).unwrap_or_default();
        let ttl = num(&var("LANE_FALLBACK_TTL"));
        Ok(Placer {
            dir: r.gate.repo_path(&project(&it)),
            cached: lane_cached(&lanes, &slug, (&day, now as f64, ttl)),
            lease: Lease::load(),
            trainee: var("TRAINEE_PASS") == "1",
            trainee_on: var("TRAINEE_HARNESS"),
            claude_full: !matches!(var("CLAUDE_FULL").as_str(), "" | "0"),
            runs: read(&sys::lane_log("DISPATCH_LANE_RUNS", "runs.jsonl")).unwrap_or_default(),
            scope: Box::new(worker::workflow_scope_held),
            holds_pr: Box::new(holds_pr),
            r,
            t,
            it,
            slug,
        })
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
    /// roster does not list it, for a start on `agent` (host_agent). A worker takes one in a repo it
    /// has cloned, on a harness it runs; this machine, one with a checkout here, on a harness it
    /// runs, that no lease or token scope holds here, and alone one that names no agent. An item
    /// tied to a lease has one taker at most, its holder. With `first`, only the machines whose
    /// `first` names a class of the item: its own canary, or a trainee floor start.
    fn takers(&self, agent: Option<&str>, first: bool) -> Vec<String> {
        let (t, me) = (&self.t, &self.t.me);
        let mut classes = vec![];
        if first && is_canary(&self.it) {
            classes.push("canary");
        }
        if first && self.trainee {
            classes.push("trainee");
        }
        if first && classes.is_empty() {
            return vec![];
        }
        let ties = self.lease.ties(&self.it);
        let tied = !ties.causes.is_empty();
        let holder = if tied {
            self.lease.host(&self.it).unwrap_or_default()
        } else {
            String::new()
        };
        let own = || {
            agent.is_none_or(|a| t.own_runs(a))
                && !(tied && self.lease.why(&ties, "").is_some())
                && self.workflow_scope_why("").is_none()
                && self.own_checkout_why().is_none()
        };
        let worker = |name: &str| {
            agent.is_some_and(|a| t.runs(name, a))
                && !self.lacks_clone(name)
                && (!has_tag(&self.it, "needs:workflow-scope")
                    || has_word(t.get("kit", name).unwrap_or(""), "ghwf"))
        };
        let lists = |row: &Value| {
            !self.dir.is_empty()
                && row
                    .at("repos")
                    .items()
                    .iter()
                    .any(|d| d.as_str() == Some(&self.dir))
        };
        let wants = |row: &Value| {
            !first
                || row
                    .at("first")
                    .items()
                    .iter()
                    .any(|c| c.as_str().is_some_and(|c| classes.contains(&c)))
        };
        let mut rows = t.roster.clone();
        if t.row(me).is_none() {
            rows.push(Value::obj(vec![("name", Value::Str(me.clone()))]));
        }
        rows.iter()
            .filter(|row| wants(row))
            .map(|row| (row, row.str_at("name")))
            .filter(|(row, name)| {
                if name == me {
                    own()
                } else {
                    lists(row) && (holder.is_empty() || *name == holder) && worker(name)
                }
            })
            .map(|(_, name)| name.to_string())
            .collect()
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
            why: before.into_iter().chain(whys).collect::<Vec<_>>().join("; "),
            ..Placed::default()
        }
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
];
