//! A pick of a pass's start round (queue.sh pick_item): the first queued item that has a place and
//! nothing holds, or why every one is held. The place is a row of the machine table (route.rs
//! place): a machine that runs the item's harness and holds its checkout, the roomiest first, a `local`
//! row last. This machine's row is a start here
//! (an empty host): the item must fit its run units (`var units_free`) and its memory's room, and,
//! with fleet workers to go to, its own pace (`var self_pace`, empty while
//! open). An item whose run was OOM-killed here is never placed here (`oom:`, ar-9741). With no row
//! taking it, the wait is this machine's: its units or memory, its pace, then what it lacks (holds).
//! The first urgent item or fresh ask waiting only on run units keeps the free ones (the reserve):
//! a later item that would use them waits too, or a stream of light
//! items starves a heavy one.
//!
//! Its `fleet-dispatch store` op, with the machine table on stdin (place_store in hosts.sh) and the
//! items, one JSON line each, in `var items`:
//! pick-item --now EPOCH --fresh-h H
//!     a record for each held item and each OOM ask, then the pick, each field NUL-ended:
//!     `skip <item> <gate id> <cause> <why>`: item_skip's record of a held item, in queue order
//!     `oom <item>`: the item waits only on its OOM kill here, so oom_ask may ask the human
//!     `pick <rc> <picked> <host> <why> <full> <reserved>`: rc 0 with the picked item and its host
//!     (empty: here), rc 1 with every hold in why; full is 1 when run units alone held them all;
//!     reserved is the item the free units wait for, or empty. `var cluster` is
//!     the pass's cluster read (cluster_words), empty while green.

use super::held::{self, Held};
use super::key_text;
use super::op::{int, Ops};
use super::pace::cluster_item;
use super::route::Placer;
use super::runnow::{runs_now, runs_now_label};
use super::startrows::item_units;
use crate::dispatch_constants::setting;
use fleet_base::call::{need, Call};
use fleet_base::json::{self, Value};
use std::io::Write;

/// What holds one item, as item_skip and the held line name it.
#[derive(Debug, PartialEq)]
struct Hold {
    why: String,
    cause: String,
    kind: &'static str,
}

impl Hold {
    fn new(why: String, cause: impl Into<String>, kind: &'static str) -> Hold {
        let cause = cause.into();
        Hold { why, cause, kind }
    }
}

/// One record of a pick, in the order it was found.
#[derive(Debug, PartialEq)]
enum Said {
    Skip(Value, &'static str, String, String),
    Oom(Value),
}

/// A pick's answer: the item and its host (empty: here), or every hold in why.
#[derive(Debug, PartialEq, Default)]
struct Picked {
    item: Option<(Value, String)>,
    why: String,
    full: bool,
    reserved: Option<Value>,
    said: Vec<Said>,
}

/// What a pick reads past the table.
struct Reads {
    now: i64,
    fresh_h: f64,
    /// DISPATCH_CLUSTER_PROJECTS: the projects whose work waits on the cluster.
    cluster_projects: String,
    /// `var cluster`, the pass's `fleet-shepherd infra` (cluster_words): why the cluster is red or
    /// unreadable, empty while green.
    cluster: String,
}

impl Reads {
    fn runs_now(&self, it: &Value) -> bool {
        runs_now(it, self.now, self.fresh_h).unwrap_or(false)
    }
}

/// An earlier run of the item was OOM-killed on this machine: `oom:` lists it.
pub(super) fn oom_here(it: &Value, me: &str) -> bool {
    let oom = it.at("oom").as_str().unwrap_or("");
    !me.is_empty() && oom.split(' ').any(|h| h == me)
}

/// Why run units hold the item, when they do: it needs more than `free`, or more than this
/// machine's memory holds (its row's free units).
fn units_why(p: &Placer, need: i64, free: i64) -> Option<String> {
    if need > free {
        let size = if need > 1 { "heavy" } else { "light" };
        let mut why = format!("{size} needs {need} run units, {free} free");
        let ties = p.lease.ties(&p.it);
        if !ties.causes.is_empty() {
            why += &format!(", and {}", p.lease.why(&ties, "-").unwrap_or_default());
        }
        return Some(why);
    }
    let mem = p.t.free(&p.t.me);
    (need > mem).then(|| format!("this machine's memory has room for {} more session(s), and no fleet worker takes it (fleet-dispatch headroom says why)", mem.max(0)))
}

/// What holds an item with a place, read in turn until one holds: the tools lease placed where
/// it is not, the workflow scope, the cluster for cluster work, then, for a start here, what
/// this machine lacks: a checkout of its repo, its harness, a free worktree slot of its repo.
/// `chit` counts the items the cluster held.
fn holds(p: &Placer, host: &str, r: &Reads, chit: &mut i64) -> Option<Hold> {
    let ties = p.lease.ties(&p.it);
    if let Some(why) = p.lease.why(&ties, host).filter(|w| !w.is_empty()) {
        let cause = ties.causes.first().map_or("", |c| c).to_string();
        return Some(Hold::new(why, cause, "login"));
    }
    if let Some(why) = p.workflow_scope_why(host) {
        return Some(Hold::new(why, "workflow scope", "scope"));
    }
    if !r.cluster.is_empty() && cluster_item(&p.it, &r.cluster_projects) {
        *chit += 1;
        let words = &r.cluster;
        let why = format!("{words}, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)");
        return Some(Hold::new(why, words.clone(), "cluster"));
    }
    if !host.is_empty() {
        return None;
    }
    if let Some(mut why) = p.own_checkout_why() {
        // An item stacked on a PR of an unmapped repo is no worker's to take.
        if !p.stray {
            why += ", and no fleet worker with one takes it now";
        }
        return Some(Hold::new(why, "no checkout here", "checkout"));
    }
    if let Some(agent) = p.host_agent().filter(|a| !p.t.own_runs(a)) {
        let why = format!("this machine does not run {agent} (its kit and fleet_harnesses, fleet-dispatch hosts), and no fleet worker that runs it takes it now");
        return Some(Hold::new(why, "harness login elsewhere", "harness"));
    }
    let full = p.t.get("slot_full", ".").unwrap_or("");
    if p.dir.is_empty() || !full.lines().any(|d| d == p.dir) {
        return None;
    }
    let repo = p.dir.rsplit('/').next().unwrap_or("");
    let repo = repo.strip_prefix('.').unwrap_or(repo);
    let why = format!("no free {repo} worktree slot here: a start this pass found every one taken");
    Some(Hold::new(why, "no free worktree slot", "slot"))
}

/// pick_item over `items`: the first with a place that nothing holds, the reserve kept.
fn pick(p: &mut Placer, items: Vec<Value>, r: &Reads) -> Picked {
    let me = p.t.me.clone();
    let free = p.t.var("units_free").trim().parse::<i64>().unwrap_or(0);
    let self_pace = p.t.var("self_pace").to_string();
    let (mut chit, mut mhit) = (0, 0);
    let (mut held, mut causes) = (vec![], String::new());
    let mut out = Picked {
        full: true,
        ..Picked::default()
    };
    for mut it in items {
        p.take(it.clone());
        let need = i64::from(item_units(&it));
        let agent = p.host_agent();
        let placed = p.place(agent.as_deref());
        let host = placed.clone().filter(|h| *h != me).unwrap_or_default();
        let (mut hold, uwait) = match placed {
            Some(_) => (None, 0),
            None => unplaced_hold(p, need, free, &self_pace),
        };
        match &hold {
            Some(h) if h.kind == "oom" => out.said.push(Said::Oom(it.clone())),
            Some(h) if h.kind == "machine" => mhit += 1,
            _ => {}
        }
        if hold.is_none() {
            hold = holds(p, &host, r, &mut chit);
        }
        match &out.reserved {
            Some(res) if hold.is_none() && host.is_empty() && !r.runs_now(&it) => {
                let why = format!(
                    "the {free} free run units wait for {} {}",
                    runs_now_label(res),
                    key_text(res, "slug")
                );
                hold = Some(Hold::new(why, "run units", "units"));
            }
            None if uwait == 1 && r.runs_now(&it) => out.reserved = Some(it.clone()),
            _ => {}
        }
        let Some(hold) = hold else {
            // The checkout its worktree is cut in, which queue.sh marks when its pool is full.
            it.put("cut_dir", Value::Str(p.dir.clone()));
            out.item = Some((it, host));
            return out;
        };
        let slug = key_text(&it, "slug");
        held.push(format!("{slug} ({})", hold.why));
        let skip_cause = skip_cause(&me, uwait, &hold.cause);
        let cause = hold.cause.replace(['\t', '\n'], " ");
        causes += &format!("{}\t{cause}\t{}\n", hold.kind, key_text(&it, "project"));
        out.full &= hold.cause == "run units";
        out.said
            .push(Said::Skip(it, hold.kind, skip_cause, hold.why));
    }
    out.why = held_why(&held, &causes, out.full, (chit, mhit));
    out
}

/// The cause a skip record carries: memory on this machine when its memory held the item, which no
/// reserved unit frees, else the hold's own.
fn skip_cause(me: &str, uwait: u8, cause: &str) -> String {
    match (uwait, me) {
        (2, "") => "memory on this machine".to_string(),
        (2, me) => format!("memory on {me}"),
        _ => cause.to_string(),
    }
}

/// What holds an item no row takes: this machine's row's wait, read in turn: an OOM kill here, its
/// run units or memory, its pace. The second value is 1 when it waits on run units, 2 when on this
/// machine's memory, which no unit reserved for it frees, else 0.
fn unplaced_hold(p: &Placer, need: i64, free: i64, self_pace: &str) -> (Option<Hold>, u8) {
    let me = &p.t.me;
    if oom_here(&p.it, me) {
        let slug = key_text(&p.it, "slug");
        let why = format!("its run was OOM-killed on {me}, and no other fleet worker takes it (agent-queue set {slug} oom= clears it)");
        return (Some(Hold::new(why, "oom-killed here", "oom")), 0);
    }
    if let Some(why) = units_why(p, need, free) {
        let uwait = if need > free { 1 } else { 2 };
        return (Some(Hold::new(why, "run units", "units")), uwait);
    }
    if self_pace.is_empty() {
        return (None, 0);
    }
    let ties = p.lease.ties(&p.it);
    let why = match p.lease.why(&ties, "-").filter(|w| !w.is_empty()) {
        Some(lease) => format!("{self_pace}, and {lease}"),
        None => format!("{self_pace}, and no fleet worker takes it"),
    };
    (Some(Hold::new(why, "machine pace", "machine")), 0)
}

/// The held line of a pick that picked nothing (held.rs): the first three held items, how many
/// more, and the wait of every queue item.
fn held_why(held: &[String], causes: &str, full: bool, (chit, mhit): (i64, i64)) -> String {
    let mut head: String = held.iter().take(3).map(|h| format!("{h}, ")).collect();
    if held.len() > 3 {
        head += &format!("{} more, ", held.len() - 3);
    }
    let h = Held {
        full,
        chit,
        mhit,
        head: &head,
        waits: "every queue item waits",
    };
    held::why(&h, causes)
}

/// The pick as its NUL-ended records.
fn records(p: &Picked) -> String {
    let mut out = String::new();
    let mut put = |f: &str| {
        out.push_str(f);
        out.push('\0');
    };
    for s in &p.said {
        match s {
            Said::Skip(it, kind, cause, why) => {
                for f in ["skip", &it.to_json(), kind, cause, why] {
                    put(f);
                }
            }
            Said::Oom(it) => {
                put("oom");
                put(&it.to_json());
            }
        }
    }
    let (rc, item, host) = match &p.item {
        Some((it, host)) => ("0", it.to_json(), host.as_str()),
        None => ("1", String::new(), ""),
    };
    let reserved = p.reserved.as_ref().map(Value::to_json).unwrap_or_default();
    let full = if p.full { "1" } else { "0" };
    for f in ["pick", rc, &item, host, &p.why, full, &reserved] {
        put(f);
    }
    out
}

pub(crate) const OPS: &Ops = &[("pick-item", &["--now", "--fresh-h"], 0, pick_op)];

/// The store op pick-item: reads the pass from its flags, env and the piped `var` map.
fn pick_op(c: &Call) -> Result<i32, String> {
    let fresh_h = need(c, "--fresh-h")?;
    let fresh_h = fresh_h
        .parse::<f64>()
        .map_err(|_| format!("pick-item: --fresh-h {fresh_h} is no number"))?;
    let mut r = Reads {
        now: int(c, "--now")?,
        fresh_h,
        cluster_projects: setting("DISPATCH_CLUSTER_PROJECTS"),
        cluster: String::new(),
    };
    let mut p = Placer::load(c)?;
    r.cluster = p.t.var("cluster").to_string();
    let items = json::values(p.t.var("items"));
    let picked = pick(&mut p, items, &r);
    let mut o = std::io::stdout().lock();
    o.write_all(records(&picked).as_bytes())
        .map_err(|e| format!("pick-item: {e}"))?;
    Ok(i32::from(picked.item.is_none()))
}

#[cfg(test)]
mod tests {
    use super::super::lease::Lease;
    use super::super::route::tests::{map_at, placer, repo_at};
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn reads(cluster: &str) -> Reads {
        Reads {
            now: 1_000_000,
            fresh_h: 6.0,
            cluster_projects: "home-config".into(),
            cluster: cluster.into(),
        }
    }

    fn items(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| v(l)).collect()
    }

    /// A placer over route.rs's table with no worker probed, so every start is a start here.
    fn here_only(units_free: &str) -> Placer {
        let mut p = placer("{}");
        p.t.roster.clear();
        p.t.maps.remove("probe");
        p.t.set("var", "units_free", units_free);
        p
    }

    #[test]
    fn a_picked_stacked_item_carries_its_pr_s_checkout_for_the_full_pool_mark() {
        let mut p = here_only("3");
        // A path every machine has stands for the PR's repo; the project's own is not cloned here.
        let map =
            r#"{"paths":{"/nowhere":"dot","/":"app"},"trackers":{"app":{"github":"o/other"}}}"#;
        map_at(&mut p, map);
        let it = r#"{"slug":"a","project":"dot","stacked_on":"b=o/other#1"}"#;
        let got = pick(&mut p, items(&[it]), &reads(""));
        assert_eq!(key_text(&got.item.unwrap().0, "cut_dir"), "/");
    }

    #[test]
    fn the_first_item_nothing_holds_is_picked_with_its_host() {
        let mut p = here_only("3");
        let got = pick(&mut p, items(&[r#"{"slug":"a"}"#]), &reads(""));
        let (it, host) = got.item.unwrap();
        assert_eq!((key_text(&it, "slug").as_str(), host.as_str()), ("a", ""));
        assert!(got.said.is_empty() && got.full && got.reserved.is_none());
        // NEGATIVE CONTROL: no units free holds it, and the held line names the units
        let mut p = here_only("0");
        let got = pick(&mut p, items(&[r#"{"slug":"a"}"#]), &reads(""));
        assert!(got.item.is_none() && got.full);
        assert!(got.why.starts_with("run units"), "{}", got.why);
        assert!(
            got.why.contains("a (light needs 1 run units, 0 free)"),
            "{}",
            got.why
        );
        let Said::Skip(_, kind, cause, _) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!((*kind, cause.as_str()), ("units", "run units"));
    }

    #[test]
    fn units_the_memory_holds_name_the_machine_and_reserve_nothing() {
        let mut p = here_only("3");
        p.t.set("room", "here", "0 0 40 1 its memory");
        let got = pick(
            &mut p,
            items(&[r#"{"slug":"u","priority":"urgent"}"#]),
            &reads(""),
        );
        let Said::Skip(_, kind, cause, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!((*kind, cause.as_str()), ("units", "memory on here"));
        assert!(
            why.starts_with("this machine's memory has room for 0 more"),
            "{why}"
        );
        // NEGATIVE CONTROL: memory is no unit a reserve could free
        assert!(got.reserved.is_none());
    }

    #[test]
    fn an_urgent_item_waiting_on_units_keeps_them_from_a_later_light_one() {
        let mut p = here_only("1");
        let list = items(&[
            r#"{"slug":"big","priority":"urgent","weight":"heavy"}"#,
            r#"{"slug":"small"}"#,
        ]);
        let got = pick(&mut p, list, &reads(""));
        assert!(got.item.is_none() && got.full);
        assert_eq!(key_text(got.reserved.as_ref().unwrap(), "slug"), "big");
        let Said::Skip(_, _, _, why) = &got.said[1] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(why, "the 1 free run units wait for urgent big");
        // NEGATIVE CONTROL: a later urgent item still takes them
        let mut p = here_only("1");
        let list = items(&[
            r#"{"slug":"big","priority":"urgent","weight":"heavy"}"#,
            r#"{"slug":"next","priority":"urgent"}"#,
        ]);
        let got = pick(&mut p, list, &reads(""));
        assert_eq!(key_text(&got.item.unwrap().0, "slug"), "next");
        // urgent is no way past a full machine
        let mut p = here_only("0");
        let list = items(&[r#"{"slug":"now","priority":"urgent"}"#]);
        assert!(pick(&mut p, list, &reads("")).item.is_none());
    }

    // ar-10416: no hold keeps queued work waiting while run units are free.
    #[test]
    fn a_short_class_s_heavy_item_waiting_on_units_keeps_none_from_a_light_one() {
        let mut p = here_only("1");
        let list = items(&[
            r#"{"slug":"big","priority":"high","weight":"heavy","short":true}"#,
            r#"{"slug":"small","priority":"high"}"#,
        ]);
        let got = pick(&mut p, list, &reads(""));
        assert_eq!(key_text(&got.item.unwrap().0, "slug"), "small");
        assert!(got.reserved.is_none());
    }

    #[test]
    fn a_heavy_item_short_of_units_leaves_them_to_a_light_one_behind_it() {
        let mut p = here_only("1");
        let big = r#"{"slug":"big","weight":"heavy"}"#;
        let list = items(&[big, r#"{"slug":"small","priority":"low","weight":"light"}"#]);
        let got = pick(&mut p, list, &reads(""));
        assert_eq!(key_text(&got.item.unwrap().0, "slug"), "small");
        assert!(got.reserved.is_none());
        // alone it waits on units, and a fleet full of units is a NOOP, not a hold (pick_stop)
        let got = pick(&mut here_only("1"), items(&[big]), &reads(""));
        assert!(got.item.is_none() && got.full, "{}", got.why);
    }

    #[test]
    fn this_machine_s_pace_holds_a_start_here_and_counts_it() {
        let mut p = here_only("3");
        p.t.set("var", "self_pace", "load 9.0 over its pace");
        let got = pick(&mut p, items(&[r#"{"slug":"a"}"#]), &reads(""));
        let Said::Skip(_, kind, _, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "machine");
        assert_eq!(why, "load 9.0 over its pace, and no fleet worker takes it");
        assert!(
            !got.full && got.why.starts_with("machine pace"),
            "{}",
            got.why
        );
        // a worker with room for one light session takes no heavy item, so the pace here holds it
        let heavy = |room: &str| {
            let mut p = placer("{}");
            repo_at(&mut p, "/r/dot", "game");
            p.t.set("var", "units_free", "3");
            p.t.set("var", "self_pace", "fleet-assess says HOLD");
            for w in ["w1", "w2"] {
                p.t.set("room", w, room);
            }
            let list = items(&[r#"{"slug":"h","project":"game","weight":"heavy"}"#]);
            pick(&mut p, list, &reads(""))
        };
        let got = heavy("1 0 50 2 x");
        assert!(got.item.is_none());
        let Said::Skip(_, kind, _, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "machine");
        assert_eq!(why, "fleet-assess says HOLD, and no fleet worker takes it");
        // NEGATIVE CONTROL: with room for two it goes to a worker past the same pace
        assert_eq!(heavy("2 0 50 2 x").item.unwrap().1, "w1");
    }

    #[test]
    fn an_item_oom_killed_here_waits_and_asks() {
        let mut p = here_only("3");
        let got = pick(
            &mut p,
            items(&[r#"{"slug":"o","oom":"w9 here"}"#]),
            &reads(""),
        );
        assert!(matches!(&got.said[0], Said::Oom(_)));
        let Said::Skip(_, kind, _, why) = &got.said[1] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "oom");
        assert!(why.contains("agent-queue set o oom= clears it"), "{why}");
        // NEGATIVE CONTROL: a kill on another machine, or a name it only opens, holds nothing here
        assert!(!oom_here(&v(r#"{"oom":"w9 her"}"#), "here"));
        assert!(!oom_here(&v(r#"{"oom":"here"}"#), ""));
    }

    #[test]
    fn cluster_work_waits_on_a_red_cluster_and_other_work_does_not() {
        let mut p = here_only("3");
        let list = items(&[
            r#"{"slug":"c1","project":"home-config"}"#,
            r#"{"slug":"c2","project":"home-config"}"#,
        ]);
        let got = pick(&mut p, list, &reads("k3s red"));
        assert!(got.why.starts_with("cluster"), "{}", got.why);
        let Said::Skip(_, kind, cause, _) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!((*kind, cause.as_str()), ("cluster", "k3s red"));
        // NEGATIVE CONTROL: work off the cluster projects is picked past a red cluster and the
        // cluster item it holds, and a green cluster holds nothing
        let mut p = here_only("3");
        let list = items(&[
            r#"{"slug":"c1","project":"home-config","priority":"high"}"#,
            r#"{"slug":"g","project":"game","priority":"low"}"#,
        ]);
        let got = pick(&mut p, list, &reads("infra: k3s nodes red"));
        assert_eq!(key_text(&got.item.unwrap().0, "slug"), "g");
        let [Said::Skip(it, _, _, why)] = &got.said[..] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(key_text(it, "slug"), "c1");
        assert_eq!(
            why,
            "infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)"
        );
        let mut p = here_only("3");
        let got = pick(
            &mut p,
            items(&[r#"{"slug":"c1","project":"home-config"}"#]),
            &reads(""),
        );
        assert!(got.item.is_some());
    }

    #[test]
    fn a_start_here_waits_for_a_checkout_and_a_free_slot() {
        let here = env!("CARGO_MANIFEST_DIR");
        let fleet = || items(&[r#"{"slug":"a","project":"fleet"}"#]);
        let mut p = here_only("3");
        repo_at(&mut p, "/nowhere", "fleet");
        let got = pick(&mut p, fleet(), &reads(""));
        let Said::Skip(_, kind, _, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "checkout");
        assert!(
            why.ends_with(", and no fleet worker with one takes it now"),
            "{why}"
        );
        let mut p = here_only("3");
        repo_at(&mut p, here, "fleet");
        p.t.set("slot_full", ".", &format!("/x\n{here}"));
        let got = pick(&mut p, fleet(), &reads(""));
        let Said::Skip(_, kind, _, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "slot");
        assert_eq!(
            why,
            "no free fleet worktree slot here: a start this pass found every one taken"
        );
        // NEGATIVE CONTROL: a full pool of another repo holds nothing
        let mut p = here_only("3");
        repo_at(&mut p, here, "fleet");
        p.t.set("slot_full", ".", "/x");
        assert!(pick(&mut p, fleet(), &reads("")).item.is_some());
    }

    #[test]
    fn a_start_here_waits_when_this_machine_does_not_run_its_harness() {
        let here = env!("CARGO_MANIFEST_DIR");
        let fleet = || items(&[r#"{"slug":"a","project":"fleet"}"#]);
        let mut p = here_only("3");
        repo_at(&mut p, here, "fleet");
        let me = p.t.me.clone();
        p.t.set("kit", &me, "");
        let got = pick(&mut p, fleet(), &reads(""));
        let Said::Skip(_, kind, cause, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(
            (*kind, cause.as_str()),
            ("harness", "harness login elsewhere")
        );
        assert!(why.starts_with("this machine does not run "), "{why}");
        assert!(
            why.ends_with(", and no fleet worker that runs it takes it now"),
            "{why}"
        );
        // NEGATIVE CONTROL: before a probe read its kit, this machine runs any harness
        let mut p = here_only("3");
        repo_at(&mut p, here, "fleet");
        assert!(pick(&mut p, fleet(), &reads("")).item.is_some());
    }

    #[test]
    fn held_items_head_the_why_and_every_queue_item_waits() {
        let mut p = here_only("0");
        let list: Vec<Value> = (1..=5)
            .map(|n| v(&format!(r#"{{"slug":"i{n}"}}"#)))
            .collect();
        let got = pick(&mut p, list, &reads(""));
        assert!(
            got.why
                .contains("i3 (light needs 1 run units, 0 free), 2 more, "),
            "{}",
            got.why
        );
        assert!(got.why.contains("every queue item waits"), "{}", got.why);
        assert!(!got.why.contains("i4"), "{}", got.why);
    }

    #[test]
    fn units_hold_past_the_free_count_and_the_memory_not_at_it() {
        // need equal to free, and to this machine's memory slots, still starts
        let mut p = here_only("1");
        p.t.set("room", "here", "1 0 40 1 its memory");
        assert!(pick(&mut p, items(&[r#"{"slug":"a"}"#]), &reads(""))
            .item
            .is_some());
        let mut p = here_only("1");
        let got = pick(
            &mut p,
            items(&[r#"{"slug":"h","weight":"heavy"}"#]),
            &reads(""),
        );
        assert!(
            got.why.contains("h (heavy needs 2 run units, 1 free)"),
            "{}",
            got.why
        );
        // memory, with units to spare, waits on memory however many units are free
        let mut p = here_only("1");
        p.t.set("room", "here", "0 0 40 1 its memory");
        let got = pick(&mut p, items(&[r#"{"slug":"m"}"#]), &reads(""));
        let Said::Skip(_, _, cause, _) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(cause, "memory on here");
        assert!(
            got.why.contains("m (this machine's memory has room for 0"),
            "{}",
            got.why
        );
        // memory with room for exactly the item leaves the wait to this machine's pace
        let mut p = here_only("3");
        p.t.set("room", "here", "1 0 40 1 its memory");
        p.t.set("var", "self_pace", "load high");
        let got = pick(&mut p, items(&[r#"{"slug":"m"}"#]), &reads(""));
        let Said::Skip(_, kind, _, _) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "machine");
        assert_eq!(skip_cause("", 2, "run units"), "memory on this machine");
        assert_eq!(skip_cause("", 1, "run units"), "run units");
    }

    #[test]
    fn work_for_the_cluster_login_waits_on_its_holder() {
        let kube = || items(&[r#"{"slug":"k","title":"kubectl get pods"}"#]);
        let mut p = here_only("3");
        p.lease = Lease::held_by(Some("w1"));
        let got = pick(&mut p, kube(), &reads(""));
        let Said::Skip(_, kind, _, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "login");
        assert!(why.contains("w1"), "{why}");
        // this machine's pace names the lease, not a worker that may take it
        let mut p = here_only("3");
        p.lease = Lease::held_by(Some("w1"));
        p.t.set("var", "self_pace", "load high");
        let got = pick(&mut p, kube(), &reads(""));
        let Said::Skip(_, kind, _, why) = &got.said[0] else {
            panic!("{:?}", got.said)
        };
        assert_eq!(*kind, "machine");
        assert!(
            why.starts_with("load high, and ") && why.contains("w1"),
            "{why}"
        );
        // NEGATIVE CONTROL: with this machine the holder, nothing holds it
        let mut p = here_only("3");
        assert!(pick(&mut p, kube(), &reads("")).item.is_some());
    }

    #[test]
    fn three_held_items_name_no_more() {
        let mut p = here_only("0");
        let list = items(&[r#"{"slug":"i1"}"#, r#"{"slug":"i2"}"#, r#"{"slug":"i3"}"#]);
        let got = pick(&mut p, list, &reads(""));
        assert!(
            got.why.contains("i3 (") && !got.why.contains("more"),
            "{}",
            got.why
        );
    }

    #[test]
    fn a_pass_held_more_by_this_machine_s_pace_than_the_cluster_leads_with_the_pace() {
        let mut p = placer("{}");
        repo_at(&mut p, "/r/dot", "home-config");
        p.t.set("var", "units_free", "3");
        p.t.set("var", "self_pace", "load high");
        let list = items(&[
            r#"{"slug":"r1","tags":"red"}"#,
            r#"{"slug":"r2","tags":"red"}"#,
            r#"{"slug":"c1","project":"home-config"}"#,
        ]);
        let got = pick(&mut p, list, &reads("k3s red"));
        assert!(got.item.is_none(), "{:?}", got.item);
        assert!(got.why.starts_with("machine pace"), "{}", got.why);
        // NEGATIVE CONTROL: one pace hold to the cluster's one, and the cluster leads
        let mut p = placer("{}");
        repo_at(&mut p, "/r/dot", "home-config");
        p.t.set("var", "units_free", "3");
        p.t.set("var", "self_pace", "load high");
        let list = items(&[
            r#"{"slug":"r1","tags":"red"}"#,
            r#"{"slug":"c1","project":"home-config"}"#,
        ]);
        let got = pick(&mut p, list, &reads("k3s red"));
        assert!(got.why.starts_with("cluster"), "{}", got.why);
        // units holds are no pace holds: two of them still leave the cluster leading
        let mut p = placer("{}");
        repo_at(&mut p, "/r/dot", "home-config");
        p.t.set("var", "units_free", "0");
        let list = items(&[
            r#"{"slug":"r1","tags":"red"}"#,
            r#"{"slug":"r2","tags":"red"}"#,
            r#"{"slug":"c1","project":"home-config"}"#,
        ]);
        let got = pick(&mut p, list, &reads("k3s red"));
        assert!(got.why.starts_with("cluster"), "{}", got.why);
    }

    #[test]
    fn records_are_nul_ended_with_the_pick_last() {
        let p = Picked {
            item: Some((v(r#"{"slug":"a"}"#), "w1".into())),
            why: String::new(),
            full: true,
            reserved: None,
            said: vec![Said::Oom(v(r#"{"slug":"o"}"#))],
        };
        assert_eq!(
            records(&p),
            "oom\0{\"slug\":\"o\"}\0pick\x000\0{\"slug\":\"a\"}\0w1\0\x001\0\0"
        );
        let held = Picked {
            why: "held".into(),
            ..Picked::default()
        };
        assert_eq!(records(&held), "pick\x001\0\0\0held\x000\0\0");
    }
}
