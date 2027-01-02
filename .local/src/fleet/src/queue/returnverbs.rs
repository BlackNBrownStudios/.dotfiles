//! The return and reclose verbs, native (was lib/settle.sh cmd_return and cmd_reclose).
//!
//! `return <slug> --why <text> [--ask <id>] [--gate <tag>]... [--drop] [--class <class>]` sends an item back to its board: it
//! closes as cancelled with end_reason: returned, its board row is un-started (the row holds the brief, so
//! nothing goes with the item), and every queued item after: it goes back too, transitively, each with
//! cancel_cause: naming the item returned (returnchain). A plain drop leaves those items dead, and a cleanup
//! that cancelled the dead ones one by one lost about 40 chains on 2026-11-12 (ar-2299). --drop closes each row
//! undelivered instead (`notes ptask drop`), the human's drop of a chain.
//!
//! --gate <tag> (a board gate tag, as `agent-queue gate` reads one) goes onto the item's row with the gates the
//! item still waits on; each must be pending now, since a clear one holds nothing, and an after/ gate whose row
//! already waits on the item's row is refused, a cycle that never clears (ar-10491). A return of the caller's own
//! item ($AGENT_QUEUE_ITEM) that keeps its row needs one: a session hands its row back because it waits on
//! something, and a row with no gate is promoted again on the next pass (ar-7205: bk-266 started 45 times
//! overnight). A shaping item (tag `shaping`) is the exception once its row reads otherwise than when it was
//! added (shape_sig:): it hands back a row it rewrote, to be picked; one left as it was would be shaped again
//! (ar-8042). An item with no row is filed a new one on its project's board with the same gates (ar-10197).
//!
//! Each item records why it went back as `return_class:`, one of RETURN_CLASSES (lib/end-reasons.conf), named by
//! --class or read off the return (returnchain.rs `link_class`); a return that says none and carries no gate, drop
//! or shaped row is refused unless the human made it (ar-12393).
//!
//! `reclose <board>:<key>` is the row close a done item's move lost: when the row's newest done item closed ok
//! with no PR and the row was not reopened since, the close-row store op closes it, the item as proof, or
//! un-starts a parent with open children; a row on a plan's rows: line that no item names goes by the newest
//! done ok item on that plan once nothing of the plan is left to run (close-plan-rows). Exit 0 when it closed or
//! un-started the row, 1 when it had nothing to close, 2 when the notes log could not be read.

use super::add::Setting;
use super::addops::{die, reopened};
use super::cancelverbs::value;
use super::close::cancel_refusal;
use super::closerows;
use super::gate::{self, State};
use super::hold::{self, World};
use super::humanwork::return_files_row;
use super::moveverbs::{op_call, world, Ends};
use super::returnchain::{return_chain, Ret};
use super::setops::chain_of;
use super::setverbs::{caller, env, exclusive, find, synced, transition, who};
use super::story::Real;
use super::{owners, store, tags, takes, waitpath};
use fleet_base::call::emit;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const RETURN_USAGE: &str =
    "usage: agent-queue return <slug> --why <text> [--ask <id>] [--gate <tag>]... [--drop] [--class <class>]";

/// The gate kinds a return names, as the refusal of one that is none lists them.
const GATE_KINDS: &str = "after/<row id>, ask/<id>, at/<YYYY-MM-DD>/<HHMM>, hold/<resource>, rbw/<folder>/<name>, pr/<owner>/<repo>/<N>, nightly/<repo>, ci/<owner>/<repo>/<workflow file>/<sha>, outbox/<slug>";

/// return's words: the slug, --why, --ask, each --gate, --drop and --class.
#[derive(Default)]
struct ReturnArgs {
    slug: String,
    why: String,
    ask: String,
    gates: Vec<String>,
    drop: bool,
    class: String,
}

pub fn return_(args: &[String]) -> i32 {
    transition(args, |s| {
        return_in(s, args, !env("AQ_RETURN_QUEUED").is_empty()).unwrap_or_else(|rc| rc)
    })
}

fn return_args(args: &[String]) -> Result<ReturnArgs, i32> {
    let mut a = ReturnArgs {
        slug: args
            .first()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| die(RETURN_USAGE))?
            .clone(),
        ..ReturnArgs::default()
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--why" => a.why = value(args, i, "--why needs a reason")?.to_string(),
            "--ask" => a.ask = value(args, i, "--ask needs an ask id")?.to_string(),
            "--class" => a.class = value(args, i, "--class needs a return class")?.to_string(),
            "--gate" => a
                .gates
                .push(value(args, i, "--gate needs a board gate tag")?.to_string()),
            "--drop" => {
                a.drop = true;
                i += 1;
                continue;
            }
            _ => return Err(die(RETURN_USAGE)),
        }
        i += 2;
    }
    if a.why.is_empty() {
        return Err(die(format!("a return says why: {RETURN_USAGE}")));
    }
    if let Some(e) = cancel_refusal(&a.why, "", &who()) {
        return Err(die(e));
    }
    if a.drop && !a.gates.is_empty() {
        return Err(die("--drop closes the rows, so --gate has nothing to gate"));
    }
    if a.drop && !a.class.is_empty() {
        return Err(die(
            "--drop is its own class (dropped), so --class has nothing to name",
        ));
    }
    Ok(a)
}

pub(super) fn return_in(s: &Setting, args: &[String], queued: bool) -> Result<i32, i32> {
    let a = return_args(args)?;
    if !a.class.is_empty() {
        if let Some(why) = Ends::read(s)?.class_refusal(&a.class) {
            return Err(die(why));
        }
    }
    let w = world(s)?;
    // Before the lock: the gate reads notes and the asks, which must not hold every other writer.
    let gates = named_gates(s, &w, &a)?;
    let lock = exclusive(s)?;
    let slug = a.slug.as_str();
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    let fs = f.to_string_lossy().into_owned();
    let shaped = held_check(s, &a, &f, &gates)?;
    if queued {
        let st = store::state_of(&s.dir, &fs);
        if st != "queued" {
            return Err(die(format!("{slug} is {st} now, not queued: not returned")));
        }
    }
    // Name the whole chain before closing any of it: a closed item no longer reads as a dependency.
    let chain = chain_of(&s.dir.join("queued"), slug, &fs);
    let aq_by = env("AGENT_QUEUE_BY");
    let r = Ret {
        slug,
        why: &a.why,
        ask: &a.ask,
        drop: a.drop,
        gates: &gates,
        shaped: &shaped,
        aq_by: &aq_by,
        class: &a.class,
        ..Ret::default()
    };
    Ok(return_chain(s, &w, &r, &chain, lock))
}

/// The --gate tags, each in its board form (an ask gate without its wait options) and
/// pending now, space-separated, each once. Refused: one that is the item's own row (it would wait on its own
/// close, which never comes), one whose row waits on the item's row (a cycle), one already clear or that can never clear, one the gate could not read, one
/// in the retired colon spelling, and one that is no board gate tag.
fn named_gates(s: &Setting, w: &World, a: &ReturnArgs) -> Result<String, i32> {
    let slug = a.slug.as_str();
    let f = if a.gates.is_empty() {
        None
    } else {
        find(s, slug, false)?
    };
    let f = f.map_or(String::new(), |f| f.display().to_string());
    let (own, prof) = (hold::item_row(&f), hold::head(&f, "profile"));
    let own_id = own.split_once(':').map_or("", |(_, id)| id);
    // The return lets go of the rows it takes, so a wait on one of those is no cycle.
    let mut names = waitpath::names(&f);
    names.retain(|n| n == own_id || n == slug);
    let mut out: Vec<String> = Vec::new();
    for g in &a.gates {
        let t = g.strip_prefix('#').unwrap_or(g);
        let behind = format!("cannot return {slug} behind {t}");
        if let Some(why) = tags::retired_colon(t) {
            return Err(die(format!("{behind}: {why}")));
        }
        let t = tags::row_gate(t, None).unwrap_or_else(|| t.to_string());
        if !own_id.is_empty() && t == format!("after/{own_id}") {
            return Err(die(format!(
                "{behind}: that is its own row, which would wait on itself for good"
            )));
        }
        if let Some(path) = t
            .strip_prefix("after/")
            .and_then(|id| waitpath::cycle(&w.dir, &prof, id, &names))
        {
            return Err(die(format!(
                "{behind}: it closes a cycle ({path}), so none of them would ever start"
            )));
        }
        let (st, why) = gate_state(w, &t);
        let why = if why.is_empty() {
            why
        } else {
            format!(" ({why})")
        };
        match st {
            Some(State::Pending) => {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
            Some(State::Clear) => return Err(die(format!("{behind}: that gate is already clear{why}, so its row would start again on the next pass; name a gate that still waits"))),
            Some(State::Dead) => return Err(die(format!("{behind}: that gate can never clear{why}"))),
            None => return Err(die(format!("{behind}: agent-queue gate could not read it; try again once notes answers"))),
            Some(State::None) => return Err(die(format!("{behind}: not a board gate tag ({GATE_KINDS})"))),
        }
    }
    Ok(out.join(" "))
}

/// How the gate verb reads `t` now: its state and why, none when it could not read it.
fn gate_state(w: &World, t: &str) -> (Option<State>, String) {
    if t.starts_with('-') {
        return (None, String::new());
    }
    match gate::verb(w, false, &[t.to_string()]) {
        Ok((lines, _)) => lines
            .into_iter()
            .next()
            .map_or((None, String::new()), |l| (Some(l.state), l.why)),
        Err(_) => (None, String::new()),
    }
}

/// The checks on the item `f` under the lock: named gates need a row to carry them, a shaping item's own return
/// with none needs its row rewritten, and any other own return of an item with a row needs a gate. The row a
/// shaped-in-place return hands back, or "".
fn held_check(s: &Setting, a: &ReturnArgs, f: &Path, gates: &str) -> Result<String, i32> {
    let (slug, fs) = (a.slug.as_str(), f.to_string_lossy());
    let row = hold::item_row(&fs);
    let boarded = !row.is_empty() || return_files_row(s, &fs, hold::ask_gated(gates));
    if !gates.is_empty() && !boarded {
        let from = store::field(f, "from");
        return Err(die(format!("cannot return {slug} behind {gates}: it has no board row to carry a gate, and none is filed for it (its project has no lab sheet, or its filer {from} files it again)")));
    }
    if a.drop || !gates.is_empty() || caller().works(&env("AGENT_QUEUE_ITEM")) != slug {
        return Ok(String::new());
    }
    let shaping = format!(" {} ", store::field(f, "tags")).contains(" shaping ");
    if !row.is_empty() && shaping {
        shaped_check(slug, f, &row)?;
        return Ok(row);
    }
    if boarded {
        return Err(die(format!("cannot return {slug} from its own session with no --gate: its row would start again on the next pass. Name what it waits on: --gate after/<row id> (a row that must close first), outbox/<slug> (a blocker you filed to the outbox with notes ptask --owner agent add, which carries #from/<slug>, marked #why/blocks-work so no other line from this item takes its place: the row waits until triage files it, then on its row), ask/<id> (an open ask, for a decision only the human makes), hold/<resource> or at/<YYYY-MM-DD>/<HHMM>")));
    }
    Ok(String::new())
}

/// A shaping item's own return with no gate: its row must read otherwise than when it was added
/// (shape_sig:), or the next pass shapes it again (ar-7205).
fn shaped_check(slug: &str, f: &Path, row: &str) -> Result<(), i32> {
    let (board, key) = super::setrows::split(row);
    let pre = format!("cannot return shaping item {slug} with no --gate");
    let Some(now) = takes::shape_sig(&Real, board, key) else {
        return Err(die(format!(
            "{pre}: its row {key} on {board} was not read; try again once notes answers"
        )));
    };
    let was = store::field(f, "shape_sig");
    if was.is_empty() {
        return Err(die(format!("{pre}: how its row read when it was added was not recorded (no shape_sig:), so name what it waits on with --gate")));
    }
    if was == now {
        return Err(die(format!("{pre}: its row {key} reads as it did when shaping began, so the next pass would shape it again. Rewrite it in place (S or M with a brief), split it (agent-queue move {slug} done --status ok), or name what it waits on with --gate")));
    }
    Ok(())
}

pub fn reclose(args: &[String]) -> i32 {
    synced(|s| reclose_in(s, args).unwrap_or_else(|rc| rc))
}

fn reclose_in(s: &Setting, args: &[String]) -> Result<i32, i32> {
    let row = args
        .first()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| die("usage: agent-queue reclose <board>:<key>"))?;
    let Some((_, key)) = row.split_once(':') else {
        return Err(die(format!("reclose: {row} is not <board>:<key>")));
    };
    let ok = |f: &Path| store::field(f, "status") == "ok";
    let (f, close) = match owners::row_last_done(&s.dir, row) {
        Some(f) if ok(&f) && store::field(&f, "pr").is_empty() => (f, "close-row"),
        _ => match plan_row_last_done(&s.dir, key) {
            Some(f) if ok(&f) => (f, "close-plan-rows"),
            _ => return Ok(1),
        },
    };
    match reopened(row, &store::field(&f, "finished")) {
        0 => return Ok(1),
        1 => {}
        _ => return Ok(2),
    }
    let more = vec![
        "--slug".into(),
        store::field(&f, "slug"),
        "--file".into(),
        f.to_string_lossy().into_owned(),
    ];
    let c = op_call(s, close, more)?;
    let said = closerows::said(&c, &Real).map_err(die)?;
    let (closed, unstarted) = (
        format!(": board row {key} closed"),
        format!(": board row {key} un-started, "),
    );
    let mut hit = false;
    for line in said {
        match line {
            Ok(l) => {
                hit |= l
                    .lines()
                    .any(|l| l.ends_with(&closed) || l.contains(&unstarted));
                emit(&l);
            }
            Err(l) => eprintln!("{l}"),
        }
    }
    Ok(if hit { 0 } else { 1 })
}

/// plan_row_last_done: the newest done item on a plan whose `rows:` line names row `key`: a plan row is no
/// item's row, so row_last_done never finds it. Each plan is read once.
fn plan_row_last_done(dir: &Path, key: &str) -> Option<PathBuf> {
    let home = env("HOME");
    let mut has: HashMap<String, bool> = HashMap::new();
    let mut found = Vec::new();
    for day in store::done_days(dir) {
        for f in store::items_in(&day) {
            let plan = store::field(&f, "plan");
            if plan.is_empty() {
                continue;
            }
            let p = crate::plans::canon(&plan, &home);
            let names = *has.entry(p.clone()).or_insert_with(|| {
                crate::plans::read(&p)
                    .is_some_and(|t| crate::plans::rows(&t).iter().any(|r| r == key))
            });
            if names {
                found.push(f);
            }
        }
    }
    store::newest_done(found)
}
