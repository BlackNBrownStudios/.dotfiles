//! own_parked_pr: a review item whose session is gone gets an owner once its PR checks finish, since
//! nothing else restarts a parked PR. Red (ci FAIL): a fix-ci session (16 of 20 parked PRs were red on
//! 2026-11-09). Green (ci PASS): a GitHub PR first gets a headless agent-land with no session
//! (headless.rs), then, once that ends without landing it, a lander that lands or closes it (brief.rs
//! land): 26 sat in review on 2026-11-12, 11 of them green. Green but in its base's merge queue: nothing, GitHub merges
//! it; green but dropped by that queue on failed checks at this head: a fix-ci session, since its own checks never go
//! red; green but taken out of the queue by hand: nothing until a person lands it. In conflict with its base (CONFLICTING),
//! whatever its checks read: the lander too, told to merge the base in first, since GitHub runs no
//! pull_request checks on a PR it cannot merge (ar-3741). It goes back to queued/ (--if review) as a
//! oneshot stamped `<fix|land>_tries: <n> <head>[ conflict]` and `pr_owner`, which item_brief reads, and
//! the next pass starts it behind every gate a queued item waits on. DISPATCH_FIX_TRIES tries of each,
//! then one ask (ask_stuck, keyed by the item's cause, else the PR) sends the item back to its row behind
//! that ask, or holds it queued/ on the ask, until the human answers (park_on_ask); dispatch files no row
//! about its own item (ar-9811). A second ask at one head is an approval: the judge answers a gate with
//! its recommend inside the post, so a head that retry did not fix would loop with nobody deciding
//! (ar-9893). The item is stamped `fix_human: <head> <owner>...` (hub-core reads it); a push starts the
//! count again, and the stamp quiets only the owners it names (#2182 sat in review green with nobody on
//! it). A session reap cannot witness (`unrecorded`, a cloud run) is never read as gone here.
//! An item a hold:<resource> tag holds (an agent-hold in force that grants it nothing) stays parked
//! whole until that frees: no rerun, lander, headless land or ask (ar-12197).
//! A keeper adopt-prs filed for an item returned to its row (`keeps:`, adopt.rs) lands nothing while that
//! item is still returned: its conflict is fix-ci's, and once green it stays parked for that item's row
//! (ar-12812).
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! own-parked-pr --fields F [--snap LINE] [--validating V] [--held WHY [--remote 1]] -- SLUG SESSION HEAD CI [MERGEABLE] [RUNS] [JOBS] < item
//!   prints what it did, nothing when it left the item parked

use super::board::{item_ask, item_cause};
use super::closers::pr_line;
use super::headless::{headless_land, Held, Land};
use super::key_text;
use super::lateconflict;
use super::marks::set;
use super::mergeask::{human_merges_pr, merge_ask, pr_open_at_filing, short, stand, Stand};
use super::op::{item, line, Ops};
use super::prreds::{infra_rerun, pr_event, stack_held, unstarted_cut};
use super::stuck::{ask_stuck, park_on_ask, Stuck};
use super::sys::{self, logline};
use crate::land::queue::headred::Standing;
use fleet_base::call::{need, Call};
use fleet_base::json::Value;
use std::cell::{OnceCell, RefCell};

const FLAGS: &[&str] = &["--fields", "--snap", "--validating", "--held", "--remote"];
pub(crate) const OPS: &Ops = &[("own-parked-pr", FLAGS, 7, own_parked_pr_op)];

/// The op's words and flags read into the PR and the pass's reading (empty runs or jobs read `-`).
fn own_parked_pr_op(c: &Call) -> Result<i32, String> {
    let w = |i: usize| match c.words.get(i).map(String::as_str) {
        None | Some("") => "-",
        Some(s) => s,
    };
    let r = Read {
        session: c.word(1, "the session")?,
        fields: need(c, "--fields")?,
        snap: RefCell::new(c.flag("--snap").unwrap_or("").to_string()),
        validating: c.flag("--validating").unwrap_or(""),
        held: Held {
            why: c.flag("--held").unwrap_or(""),
            remote: c.flag("--remote") == Some("1"),
        },
    };
    let pr = Pr {
        slug: c.word(0, "the item's slug")?,
        head: c.word(2, "the head")?.trim_start_matches('-'),
        ci: c.word(3, "the ci reading")?,
        mergeable: c.words.get(4).map_or("", String::as_str),
        runs: w(5),
        jobs: w(6),
    };
    Ok(line(own_parked_pr(&pr, &item(c)?, &r)))
}

/// What the pass read about the item, past its PR: its session, the PR fields a live read asks for, the
/// reap's prefetched PR line (emptied once a live read confirms it), the live validate item of a green
/// critical PR, and the headless start gate.
pub(super) struct Read<'a> {
    pub(super) session: &'a str,
    pub(super) fields: &'a str,
    pub(super) snap: RefCell<String>,
    pub(super) validating: &'a str,
    pub(super) held: Held<'a>,
}

impl Read<'_> {
    /// pr_snap_live: true when the item's PR reading did not come from the reap's prefetch, or a live
    /// read prints the same line; else false, logged, and the next pass acts on its own read. Asked
    /// before an item is requeued or its jobs rerun, since the prefetch is up to one reap old. A confirmed
    /// reading is dropped, so a second ask reads nothing twice. A live mergeable of UNKNOWN (GitHub
    /// recomputing after a base push) agrees with the prefetch's (ar-9893: 9 of 94 skips in 36h).
    fn snap_live(&self, slug: &str, it: &Value) -> bool {
        let snap = self.snap.borrow().clone();
        if snap.is_empty() {
            return true;
        }
        let pr = key_text(it, "pr");
        let live = pr_line(&pr, &key_text(it, "project"), self.fields, ".").unwrap_or_default();
        let s: Vec<&str> = snap.split_whitespace().collect();
        let mut l: Vec<&str> = live.split_whitespace().collect();
        if l.get(4) == Some(&"UNKNOWN") {
            l[4] = s.get(4).copied().unwrap_or("");
        }
        if l == s {
            self.snap.borrow_mut().clear();
            return true;
        }
        let live = if live.is_empty() { "unreadable" } else { &live };
        logline(&format!("queue item {slug}: PR {pr} read {live} live, {snap} at the reap's start; left for the next pass"));
        false
    }
}

/// The pass's reading of the PR: its head, ci (PASS, FAIL, INFRA...), mergeable, and its red runs and
/// jobs (`-` for none).
pub(super) struct Pr<'a> {
    pub(super) slug: &'a str,
    pub(super) head: &'a str,
    pub(super) ci: &'a str,
    pub(super) mergeable: &'a str,
    pub(super) runs: &'a str,
    pub(super) jobs: &'a str,
}

/// The owner a parked PR gets: who (fix or land), the verb its note says, its color, the tries stamp's
/// tail, and the requeue's cause on the run's outcome (a green PR's lander merges the run's diff
/// unchanged, so that run is filed unrated, land; a red one rates as redo, and a conflicting one by when it
/// conflicted, lateconflict.rs, asked as the item is requeued).
struct Owner {
    owner: &'static str,
    verb: &'static str,
    color: &'static str,
    why: &'static str,
    cause: &'static str,
}

fn owner_of(mergeable: &str, ci: &str, it: &Value, keeper: bool) -> Option<Owner> {
    let o = |owner, verb, color, why, cause| Owner {
        owner,
        verb,
        color,
        why,
        cause,
    };
    Some(match (mergeable, ci) {
        // a legal-pr or auth-pr item's conflict is fix-ci's: it lands nothing, and the human cannot merge a conflict either (ar-9893)
        // and so is a keeper's, which lands nothing (ar-12812)
        ("CONFLICTING", _) if keeper || human_merges_pr(it, "land", "", || false) => o(
            "fix",
            "fix-ci",
            "in conflict with its base",
            " conflict",
            "conflict",
        ),
        ("CONFLICTING", _) => o(
            "land",
            "land",
            "in conflict with its base",
            " conflict",
            "conflict",
        ),
        (_, "FAIL") => o("fix", "fix-ci", "red", "", "fix-ci"),
        (_, "PASS") => o("land", "land", "green", "", "land"),
        _ => return None,
    })
}

/// The owner of a green PR its base's merge queue dropped on failed checks at this head: its own checks stay green, so a
/// lander would only be refused the enqueue (headred::refusal).
const DROPPED: Owner = Owner {
    owner: "fix",
    verb: "fix-ci",
    color: "red in its merge queue",
    why: " queue",
    cause: "fix-ci",
};

/// own_parked_pr: what it did to the item, None when it left it parked (module doc).
pub(super) fn own_parked_pr(p: &Pr, it: &Value, r: &Read) -> Option<String> {
    let (slug, head, unrecorded) = (p.slug, p.head, r.session == "unrecorded");
    if let Some(why) = tag_held(it) {
        logline(&format!("queue item {slug}: held on {why}: its PR stays parked, no lander, no land try and no ask"));
        return None;
    }
    let ci = match runner_cut(p, it, r) {
        Ok(ci) => ci,
        Err(out) => return out,
    };
    let kept = kept_returned(it);
    let mut o = owner_of(p.mergeable, ci, it, kept.is_some())?;
    if let (Some(k), "land") = (&kept, o.owner) {
        logline(&format!("queue item {slug}: keeps PR {} {} for {k}, returned to its row: it stays parked, and {k} lands it once that row's gate clears", key_text(it, "pr"), o.color));
        return None;
    }
    // A green PR the human merges gets a merge ask (ar-10621); a red one still gets fix-ci.
    let at = OnceCell::new();
    let at = || at.get_or_init(|| stand(slug, it, head));
    if human_merges_pr(it, o.owner, o.color, || *at() == Stand::Approved) {
        return merge_ask(slug, it, head, o.color, || *at() == Stand::Unasked, r);
    }
    // A green critical PR waiting on its validate item has a lander: that item's session.
    let green = o.color == "green";
    if (green && !r.validating.is_empty()) || head.is_empty() || unrecorded {
        return None;
    }
    if green {
        o = queue_owner(slug, it, head, o)?;
    }
    if o.cause == "fix-ci" && stack_held(slug, it) {
        return None;
    }
    let fix = fix_tries("own-parked-pr")?;
    let mut tries = tried(it, o.owner);
    let human = key_text(it, "fix_human");
    let (howners, kind, clear) = escalation(slug, it, &o, head, &human, (&mut tries, fix))?;
    let (pr, note) = (key_text(it, "pr"), key_text(it, "note"));
    // One owner per PR.
    if parked_twin(slug, it, &pr, &note, o.color, head) {
        return None;
    }
    if !r.snap_live(slug, it) {
        return None;
    }
    if tries < fix {
        return give(p, it, &o, r, (tries, fix), clear);
    }
    let asked = Asked {
        tries,
        howners: &howners,
        kind,
        human: &human,
    };
    ask_human(p, it, &o, r, &asked)
}

/// The item a keeper's `keeps:` names, while that item is still returned to its board row (queue::owners
/// returned); None for an item that keeps none, or once that item runs again (parked_twin then drops the
/// keeper as its duplicate), closed for good, or once its board row closed and can never reopen it (the
/// keeper is then a plain adopted PR, landed as any). An item the queue
/// cannot show reads None: a keeper whose kept item vanished owns its PR as any adopted one.
fn kept_returned(it: &Value) -> Option<String> {
    let k = key_text(it, "keeps");
    if k.is_empty() {
        return None;
    }
    sys::show(&k)
        .filter(crate::queue::returned::waits)
        .map(|_| k)
}

/// The hold/<resource> tag holding the item now (queue::hold::resource_held), None for none. Judged
/// before any rerun, lander, headless land or ask: a land try on a paused item spent its tries and moved
/// it to queued/, and a green PR landed past the pause (ar-12197: #7178, hold ar-8003-rewrites).
fn tag_held(it: &Value) -> Option<String> {
    let tags = key_text(it, "tags");
    if !tags
        .split_whitespace()
        .any(|t| crate::queue::gatetag::hold_res(t).is_some())
    {
        return None;
    }
    crate::queue::hold::resource_held(crate::stage_hold::HOLD_BIN, &tags, &key_text(it, "file"))
}

/// INFRA (a pr-ci line, or a FAIL of jobs that ran no step or stopped at the image pull): the runners'
/// red, where fix-ci finds nothing to fix (#3516, #3538 and #3576 spent two tries each). Its failed jobs
/// are rerun once per head (Err, what it did; Err(None) when the prefetch is stale); a head already rerun
/// reads FAIL, so a job the code hangs still reaches fix-ci. Ok is the ci the owner is chosen by.
fn runner_cut<'a>(p: &Pr<'a>, it: &Value, r: &Read) -> Result<&'a str, Option<String>> {
    let unrecorded = r.session == "unrecorded";
    let ci = p.ci;
    if !(ci == "INFRA"
        || (ci == "FAIL" && !unrecorded && unstarted_cut(p.slug, it, p.head, p.jobs)))
    {
        return Ok(ci);
    }
    if !unrecorded {
        if !r.snap_live(p.slug, it) {
            return Err(None);
        }
        if let Some(l) = infra_rerun(p.slug, it, p.head, p.runs) {
            return Err(Some(l));
        }
    }
    Ok("FAIL")
}

/// The leading number of the item's `<owner>_tries` stamp, 0 for none.
fn tried(it: &Value, owner: &str) -> i64 {
    let stamp = key_text(it, &format!("{owner}_tries"));
    let first = stamp.split(' ').next().unwrap_or("");
    let digits = !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit());
    if digits {
        first.parse().unwrap_or(0)
    } else {
        0
    }
}

/// The item's fix_human stamp read against this head: its owners left, the ask's kind and the fields to
/// write; None while an ask for it is open. Owners named: the stamp is for this head. Stamped and out of
/// tries, it waits while an ask for it is open (or unread); with none it asks again, as an approval when it
/// recorded one (ar-9901). A stamp for another head is cleared with its tries.
fn escalation(
    slug: &str,
    it: &Value,
    o: &Owner,
    head: &str,
    human: &str,
    (tries, fix): (&mut i64, i64),
) -> Option<(String, &'static str, Vec<String>)> {
    let mut kind = "gate";
    let mut clear: Vec<String> = vec![];
    let (mut howners, esc) = fix_human_escalated(human, o.owner, head);
    if !howners.is_empty() {
        if esc && *tries >= fix {
            let open = crate::ask::cli::list_open()
                .ok()
                .map(|a| item_ask(slug, it, &a));
            if open.as_deref() != Some("") {
                return None;
            }
            howners = without(&howners, o.owner);
            if !key_text(it, "ask").is_empty() {
                kind = "approval";
            }
        }
        // A head-only stamp goes back written out in full, so the item names its owners.
        clear.push(format!("fix_human={head} {howners}"));
    } else if !human.is_empty() {
        *tries = 0;
        clear.extend(["fix_human=", "fix_tries=", "land_tries="].map(String::from));
    }
    Some((howners, kind, clear))
}

/// A try left: a green PR lands headless when it can, else the item is requeued to its owner and the
/// requeue logged and put on the chain.
fn give(
    p: &Pr,
    it: &Value,
    o: &Owner,
    r: &Read,
    (tries, fix): (i64, i64),
    clear: Vec<String>,
) -> Option<String> {
    let (slug, head, h) = (p.slug, p.head, short(p.head));
    let pr = key_text(it, "pr");
    if o.color == "green" {
        if let Land::Taken(l) = headless_land(slug, it, &pr, head, &r.held) {
            return l;
        }
    }
    let n = tries + 1;
    requeue(p, it, o, (n, fix), clear)?;
    logline(&format!(
        "reaped {}: queue item {slug} requeued for {}, PR {pr} {} at {h} (try {n} of {fix})",
        r.session, o.verb, o.color
    ));
    let said = format!("PR {} with nobody on it: {} try {n}", o.color, o.verb);
    pr_event("requeued", slug, it, &said, head);
    Some(format!(
        "{} queue item {slug} (PR {pr} {} at {h}, try {n} of {fix})",
        o.verb, o.color
    ))
}

/// What the ask of a PR out of tries carries: its tries, the stamp's owners left, the ask's kind, and
/// the fix_human stamp to put back when no ask takes it.
struct Asked<'a> {
    tries: i64,
    howners: &'a str,
    kind: &'static str,
    human: &'a str,
}

/// Out of tries: the human is asked. The live read comes first, then the stamp, so a failed write never
/// asks twice; a post no ask took puts the stamp back to what it was, so the next pass asks again.
fn ask_human(p: &Pr, it: &Value, o: &Owner, r: &Read, a: &Asked) -> Option<String> {
    let (slug, head, h, tries) = (p.slug, p.head, short(p.head), a.tries);
    let pr = key_text(it, "pr");
    let owners = if a.howners.is_empty() {
        String::new()
    } else {
        format!(" {}", a.howners)
    };
    if !pr_open_at_filing(slug, it, head, r.fields)
        || !set(slug, &[&format!("fix_human={head}{owners} {}", o.owner)])
    {
        return None;
    }
    let said = format!(
        "PR {pr} is {} at {h} after {tries} {} tries",
        o.color, o.verb
    );
    let (repo, num) = sys::split_ref(&pr);
    let repo = repo.rsplit('/').next().unwrap_or(repo);
    let cause = item_cause(Some(it), &format!("pr-{repo}-{num}"));
    let question = format!(
        "PR {pr} is {} after {tries} {} tries; retry it with your direction, or close it?",
        o.color, o.verb
    );
    let ask = Stuck {
        cause: &cause,
        question: &question,
        context: &said,
        kind: a.kind,
    };
    let where_ = match ask_stuck(slug, it, &ask) {
        Ok(w) => w,
        Err(why) => {
            set(slug, &[&format!("fix_human={}", a.human)]);
            logline(&format!(
                "queue item {slug}: {said}, and no ask took it ({why}); the next pass asks again"
            ));
            return None;
        }
    };
    // Held on it at once (its row behind the ask, or queued/ with the ask's hold tag); one the move refused stays in review for settle_item.
    let park = park_on_ask(slug, &format!("{said}; {where_}"), &["review"]).unwrap_or_else(|| {
        set(slug, &[&format!("note={said}; {where_}")]);
        "left in review".into()
    });
    logline(&format!("queue item {slug}: {said}, {where_}, {park}"));
    Some(format!(
        "asked about queue item {slug} ({said}, {where_}, {park})"
    ))
}

/// DISPATCH_FIX_TRIES from dispatch.conf, None (said under `who`) when the conf does not read: the
/// caller then leaves the item as it was.
pub(super) fn fix_tries(who: &str) -> Option<i64> {
    crate::dispatch_conf::Conf::load()
        .and_then(|c| c.whole("DISPATCH_FIX_TRIES"))
        .map_err(|why| logline(&format!("{who}: DISPATCH_FIX_TRIES did not read ({why})")))
        .ok()
}

/// The requeue of a parked PR to its owner: stamped `<owner>_tries: <n> <head><why>`, `pr_owner`, a
/// oneshot, then moved to queued/ (--if review). A tier-3 lander runs on claude: agent-land's Review line
/// comes from /code-review high, which a headless harness cannot run.
fn requeue(
    p: &Pr,
    it: &Value,
    o: &Owner,
    (n, fix): (i64, i64),
    mut clear: Vec<String>,
) -> Option<()> {
    let (slug, head) = (p.slug, p.head);
    let pr = key_text(it, "pr");
    // Before the item is written: it may wait on a fetch.
    let cause = match o.cause {
        "conflict" => lateconflict::cause(slug, it, head, p.ci),
        c => c,
    };
    let cleanup = crate::env_set("DISPATCH_CLEANUP_PROJECTS").unwrap_or_default();
    if o.owner == "land" && super::reads::item_tier(it, &cleanup) == 3 {
        clear.push("agent=claude".into());
    }
    if let Some(t) = super::scope::workflow_scope(it, &pr) {
        clear.push(format!("tags={t}"));
    }
    let mut fields = vec![
        format!("{}_tries={n} {head}{}", o.owner, o.why),
        format!("pr_owner={}", o.owner),
        "mode=oneshot".into(),
    ];
    fields.extend(clear);
    fields.push(format!(
        "note=PR {pr} {} at {}; {} try {n} of {fix}",
        o.color,
        short(head),
        o.verb
    ));
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    if !set(slug, &fields) {
        return None;
    }
    sys::call_ran(sys::queue(&[
        "move", slug, "queued", "--cause", cause, "--if", "review",
    ]))
    .ok()
    .then_some(())
}

/// `owners` less the first word that is `owner`.
fn without(owners: &str, owner: &str) -> String {
    let mut gone = false;
    let kept: Vec<&str> = owners
        .split_whitespace()
        .filter(|w| {
            gone || *w != owner || {
                gone = true;
                false
            }
        })
        .collect();
    kept.join(" ")
}

/// fix_human_escalated: whether the `fix_human: <head> <owner>...` stamp quiets `owner` (fix or land) at
/// PR head `head`, with the owners it names at that head, none when it is for another head (a push starts
/// the count again). A stamp from before it named its owners (the head alone) was a fix-ci row. The case
/// table is tests/fixtures/fix-human-stamp.tsv, which hub-core's queue::fix_human_escalated reads too.
pub(super) fn fix_human_escalated(stamp: &str, owner: &str, head: &str) -> (String, bool) {
    let (h, o) = stamp.split_once(' ').unwrap_or((stamp, ""));
    let (h, o) = (h.trim(), o.trim());
    if h.is_empty() || h != head {
        return (String::new(), false);
    }
    let o = if o.is_empty() { "fix" } else { o };
    (o.to_string(), o.split_whitespace().any(|w| w == owner))
}

/// The owner of a green PR once its merge queue is read: LANDER when it is free to land, DROPPED for one the queue
/// dropped, None for one parked (queued, taken out by hand, or not read).
fn queue_owner(slug: &str, it: &Value, head: &str, lander: Owner) -> Option<Owner> {
    match super::queued::standing(it, head)? {
        Standing::Free => return Some(lander),
        Standing::Red(why) => {
            logline(&format!("queue item {slug}: {why}"));
            return Some(DROPPED);
        }
        Standing::Queued => merge_queue_parked(slug, it, head),
        Standing::ByHand(who) => taken_out(slug, it, head, &who),
    }
    None
}

/// A green PR in its merge queue: no lander, no land try and no ask, however far the base moves (ar-11441: #6735, 96 deep
/// at 7 merges an hour, spent both tries and was asked about). `headless_land:` names the head, so its merge goes to a
/// headless agent-land, which files its After deploy: steps (merged_handoff, settle_tree.rs), whoever enqueued it. A split
/// item's merge is its next run's to record.
fn merge_queue_parked(slug: &str, it: &Value, head: &str) {
    let stamped = key_text(it, "headless_land").split_whitespace().next() == Some(head);
    let split = key_text(it, "partial") + &key_text(it, "later_prs");
    if !stamped && split.is_empty() {
        let host = crate::hosts::short_name();
        set(slug, &[&format!("headless_land={head} {host} queue")]);
    }
    let (pr, h) = (key_text(it, "pr"), short(head));
    logline(&format!("queue item {slug}: PR {pr} at {h} waits in its merge queue: it stays parked, no lander and no land try"));
}

/// A green PR a person took out of its merge queue at this head: a hold, so dispatch enqueues it no more (ar-12804), said
/// once in its note.
fn taken_out(slug: &str, it: &Value, head: &str, who: &str) {
    let by = if who.is_empty() {
        String::new()
    } else {
        format!(" by {who}")
    };
    let pr = key_text(it, "pr");
    let (repo, n) = sys::split_ref(&pr);
    let said = format!("PR {pr} was taken out of its merge queue by hand{by} at {}: it stays parked until a person runs kblab land merge {n} --repo {repo} --item {slug}", short(head));
    if key_text(it, "note") != said && set(slug, &[&format!("note={said}")]) {
        logline(&format!("queue item {slug}: {said}"));
    }
}

/// parked_twin: another live item outranks this one on its PR (pr_twin_owner), which then stays in review,
/// said once in its note. An item adopt-prs filed is dropped as that owner's duplicate instead, so the PR
/// keeps one live item (ar-11516).
fn parked_twin(slug: &str, it: &Value, pr: &str, note: &str, color: &str, head: &str) -> bool {
    let Some(twin) = pr_twin_owner(slug, it) else {
        return false;
    };
    let h = short(head);
    let said = format!("PR {pr} is worked by queue item {twin}");
    if key_text(it, "from") == "auto:adopt" {
        let drop = sys::queue(&["drop", slug, "--dup-of", &twin, "--why", &said]);
        if sys::call_ran(drop).ok() {
            logline(&format!("queue item {slug}: PR {pr} {color} at {h} is worked by queue item {twin}, so its adopted item is dropped as a duplicate"));
            return true;
        }
    }
    if note != said {
        set(slug, &[&format!("note={said}")]);
        logline(&format!(
            "queue item {slug}: PR {pr} {color} at {h}, left to queue item {twin}, which owns it"
        ));
    }
    true
}

/// pr_twin_owner: the other live queue item that owns this one's PR, by agent-queue's one owner rule
/// (owner-check --twin, queue/owners.rs); None when this item is the owner, or the queue cannot be read.
/// `set pr=` never refuses a twin, so two items can park on one PR (ucp-486 and ucp-486-finish-landing
/// both named #2127, ar-6427). A land step of the PR owns it too, unless it is in review holding no PR of
/// its own (owner-check's step column) with its session gone (ar-9850). A bare pr: names no repo to match.
fn pr_twin_owner(slug: &str, it: &Value) -> Option<String> {
    let prs = key_text(it, "pr").to_lowercase();
    let mut args = vec![
        "owner-check",
        "--self",
        slug,
        "--land-steps",
        "--twin",
        "--all",
    ];
    let refs: Vec<&str> = prs.split_whitespace().filter(|r| repo_ref(r)).collect();
    if refs.is_empty() {
        return None;
    }
    for r in &refs {
        args.extend(["--pr", r]);
    }
    let out = sys::queue_read(&args).out;
    out.lines().find_map(|l| {
        let c: Vec<&str> = l.split('\t').collect();
        let col = |i: usize| c.get(i).copied().filter(|s| *s != "-").unwrap_or("");
        let (twin, step, sess, host) = (col(1), col(3), col(4), col(5));
        let (server, session) = sess.split_once(':').unwrap_or((sess, sess));
        let gone = step == "1" && !super::hostlive::session_live(server, session, host);
        (!gone && !twin.is_empty()).then(|| twin.to_string())
    })
}

/// `^[^/ ]+/[^/ ]+#[0-9]+$`.
fn repo_ref(r: &str) -> bool {
    let Some((repo, n)) = r.rsplit_once('#') else {
        return false;
    };
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && !name.contains('/')
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn every_row_of_the_fix_human_stamp_table() {
        let table = include_str!("../../../../../tests/fixtures/fix-human-stamp.tsv");
        let mut n = 0;
        for line in table
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let cols: Vec<&str> = line.split('\t').collect();
            let [stamp, owner, head, want, case] = cols[..] else {
                panic!("five columns: {line}");
            };
            let stamp = if stamp == "-" { "" } else { stamp };
            let (owners, esc) = fix_human_escalated(stamp, owner, head);
            assert_eq!(esc, want == "yes", "{line}: {case}");
            // own_parked_pr keeps a stamp for this head by its printed owners, and clears one for another head
            let this_head = stamp.split_whitespace().next() == Some(head);
            assert_eq!(!owners.is_empty(), this_head, "{line}: {case}");
            n += 1;
        }
        assert!(n >= 14, "the fixture lost its rows: {n}");
    }

    #[test]
    fn without_drops_the_first_owner_word_alone() {
        assert_eq!(without("fix land", "fix"), "land");
        assert_eq!(without("land", "land"), "");
        assert_eq!(without("fix fix", "fix"), "fix");
    }

    #[test]
    fn a_twin_ref_names_owner_repo_and_number() {
        assert!(repo_ref("o/game#12"));
        assert!(!repo_ref("12"));
        assert!(!repo_ref("o/g/x#12"));
        assert!(!repo_ref("o/game#x"));
    }

    #[test]
    fn a_green_or_conflicting_pr_is_the_landers_unless_a_human_or_keeper_holds_it() {
        let plain = fleet_base::json::parse(r#"{"tags":"","pr_owner":"fix"}"#).unwrap();
        let legal = fleet_base::json::parse(r#"{"tags":"legal-pr","pr_owner":"fix"}"#).unwrap();
        let of = |mergeable: &str, ci: &str, it: &Value, keeper: bool| {
            owner_of(mergeable, ci, it, keeper).map(|o| (o.owner, o.verb, o.color, o.cause))
        };
        let conflict = "in conflict with its base";
        for it in [&plain, &legal] {
            assert_eq!(
                of("MERGEABLE", "FAIL", it, false),
                Some(("fix", "fix-ci", "red", "fix-ci"))
            );
            // human_merges_pr then bars this lander for a PR the human merges (its own table).
            assert_eq!(
                of("MERGEABLE", "PASS", it, false),
                Some(("land", "land", "green", "land"))
            );
            assert_eq!(of("MERGEABLE", "PENDING", it, false), None);
        }
        let fix = Some(("fix", "fix-ci", conflict, "conflict"));
        assert_eq!(of("CONFLICTING", "PASS", &legal, false), fix);
        assert_eq!(of("CONFLICTING", "PASS", &plain, true), fix);
        // NEGATIVE CONTROL: any other conflict is a lander's.
        assert_eq!(
            of("CONFLICTING", "PASS", &plain, false),
            Some(("land", "land", conflict, "conflict"))
        );
    }

    /// parked_twin of item t on o/r#4 over the owner check's answer, and the calls it made.
    fn twin(it: &str, owners: &str, note: &str, drop_rc: i32) -> (bool, Vec<String>) {
        let s = Script::new();
        s.ok("agent-queue owner-check --self t", owners)
            .on("agent-queue drop t", drop_rc, "", "")
            .ok("agent-queue set t", "")
            .ok("logger", "");
        let it = fleet_base::json::parse(it).unwrap();
        (
            parked_twin("t", &it, "o/r#4", note, "red", "abcdef0123"),
            s.log(),
        )
    }

    #[test]
    fn a_pr_another_item_works_is_left_to_it() {
        const IT: &str = r#"{"slug":"t","pr":"o/r#4"}"#;
        const TWIN: &str = "x\tu\tx\t0\t-\t-\n";
        const SAID: &str = "PR o/r#4 is worked by queue item u";
        let asked = |log: &[String], what: &str| log.iter().filter(|l| l.contains(what)).count();
        let (left, log) = twin(IT, TWIN, "", 0);
        assert!(left);
        assert_eq!(
            asked(&log, &format!("agent-queue set t note={SAID}")),
            1,
            "{log:?}"
        );
        assert_eq!(asked(&log, "agent-queue drop"), 0);
        // Said once: a note that already names it is not written again.
        let (left, log) = twin(IT, TWIN, SAID, 0);
        assert!(left && asked(&log, "agent-queue set") == 0, "{log:?}");
        // NEGATIVE CONTROL: no other item, or a row that names none, leaves the PR to this one
        for none in ["", "x\t-\tx\t0\t-\t-\n"] {
            let (left, log) = twin(IT, none, "", 0);
            assert!(!left && asked(&log, "agent-queue set") == 0, "{log:?}");
        }
    }

    #[test]
    fn an_adopted_item_is_dropped_as_the_duplicate_of_the_one_that_works_its_pr() {
        const IT: &str = r#"{"slug":"t","pr":"o/r#4","from":"auto:adopt"}"#;
        let (left, log) = twin(IT, "x\tu\tx\t0\t-\t-\n", "", 0);
        let drop = "agent-queue drop t --dup-of u --why PR o/r#4 is worked by queue item u";
        assert!(left && log.iter().any(|l| l == drop), "{log:?}");
        assert!(
            !log.iter().any(|l| l.contains("agent-queue set")),
            "{log:?}"
        );
        // One the queue will not drop is noted like any other, so the next pass reads why it waits.
        let (left, log) = twin(IT, "x\tu\tx\t0\t-\t-\n", "", 1);
        assert!(
            left && log.iter().any(|l| l.contains("agent-queue set t note=")),
            "{log:?}"
        );
    }

    #[test]
    fn a_red_its_runner_caused_is_rerun_only_on_a_live_reading() {
        let it = fleet_base::json::parse(r#"{"slug":"t","project":"p","pr":"o/r#4"}"#).unwrap();
        let cut = |ci: &str, session: &str, snap: &str| {
            let s = Script::new();
            s.ok("agent-core forge dir", "")
                .ok("agent-core forge view", "{}")
                .ok("agent-core pr-ci line", "OPEN - abc PASS MERGEABLE")
                .ok("logger", "");
            let pr = Pr {
                slug: "t",
                head: "abc",
                ci,
                mergeable: "MERGEABLE",
                runs: "-",
                jobs: "-",
            };
            let read = Read {
                session,
                fields: "state",
                snap: RefCell::new(snap.into()),
                validating: "",
                held: Held {
                    why: "",
                    remote: false,
                },
            };
            runner_cut(&pr, &it, &read).map(String::from)
        };
        assert_eq!(
            cut("PASS", "gone", "OPEN - abc FAIL MERGEABLE"),
            Ok("PASS".into())
        );
        // An item with no session recorded, or a run with nothing to rerun, goes on as a plain red.
        assert_eq!(
            cut("INFRA", "unrecorded", "OPEN - abc FAIL MERGEABLE"),
            Ok("FAIL".into())
        );
        assert_eq!(cut("INFRA", "gone", ""), Ok("FAIL".into()));
        // The PR moved since the reap read it: the next pass acts on its own reading.
        assert_eq!(
            cut("INFRA", "gone", "OPEN - abc INFRA MERGEABLE"),
            Err(None)
        );
    }
}
