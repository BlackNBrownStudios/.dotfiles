//! A row's tail (collect/row.rs, after its wait): the bucket, its finished flag, a stopped turn
//! and the blockers; the fact a nudge is keyed on and whether it was nudged or escalated; and the
//! row's tab-separated record. The row's earlier steps hand their values over as `Cells`, named as
//! the bash collect_row's locals were (collect/row.rs fills them); the reads that touch a store or a file go through `Reads`,
//! so the rules here are tested on facts alone.

use super::bucket::{self, Facts, Rule};
use super::own_prs::{is_ref, ref_repo};
use super::prs_store;
use crate::json;
use std::collections::HashMap;

/// How many of `CELLS` open it as session_bucket's first arguments, in its order.
const BUCKET_ARGS: usize = 21; // mechanism: session_bucket's argument count

/// The row values the tail reads, by the names of the bash locals they were.
pub const CELLS: &[&str] = &[
    "status",
    "plan",
    "asks",
    "hv",
    "bidle",
    "g",
    "dirty",
    "ahead",
    "pr",
    "state",
    "ci",
    "inpr",
    "red",
    "phases",
    "pq",
    "conflicts",
    "ojob",
    "names",
    "landed",
    "bitem",
    "wait_on",
    "host",
    "idle",
    "sid",
    "transcript",
    "started",
    "now",
    "pdone",
    "ptotal",
    "carried",
    "dlive",
    "landers",
    "parkn",
    "wend",
    "askids",
    "askfor",
    "prs",
    "cwd",
    "edited",
    "xr",
    "branch",
    "fork",
    "oid",
    "land_wait",
    "irow",
    "gd",
    "islugs",
    "target",
    "ctx",
    "planf",
    "pane",
    "dsp",
    "pnext",
    "behind",
    "work",
    "jobs",
    "human",
    "parked",
    "compactions",
    "topic",
    "doing",
    "said",
    "gate",
    "test",
    "mh",
    "plj",
    "acct",
    "irel",
    "iby",
    "act",
    "ownask",
    "inplan",
    "cwin",
    "qwait",
    "qdepth",
    "prun",
    "pwq",
    "shown",
    "mman",
    "since",
    "qrepo",
    "qpr",
    "mdl",
    "harn",
    "qdir",
    "qslot",
    "iat",
    "age",
    "asked",
    "draft",
];

/// The row's values by name: every name of `CELLS` once, no other.
pub struct Cells<'a>(HashMap<&'a str, &'a str>);

impl<'a> Cells<'a> {
    pub fn new(m: HashMap<&'a str, &'a str>) -> Result<Cells<'a>, String> {
        if let Some(k) = m.keys().find(|k| !CELLS.contains(k)) {
            return Err(format!("no cell {k}"));
        }
        match CELLS.iter().find(|k| !m.contains_key(*k)) {
            Some(k) => Err(format!("cell {k} missing")),
            None => Ok(Cells(m)),
        }
    }

    /// The cells of `name=value` words, each name once.
    #[cfg(test)]
    pub fn parse(words: &'a [String]) -> Result<Cells<'a>, String> {
        let mut m = HashMap::new();
        for w in words {
            let Some((k, v)) = w.split_once('=') else {
                return Err(format!("cell {w:?} is not name=value"));
            };
            if m.insert(k, v).is_some() {
                return Err(format!("cell {k} given twice"));
            }
        }
        Cells::new(m)
    }

    /// `$name`; a name outside `CELLS` is a bug in this file.
    pub fn v(&self, name: &str) -> &'a str {
        debug_assert!(CELLS.contains(&name), "no cell {name}");
        self.0.get(name).copied().unwrap_or("")
    }

    /// `${name:-<alt>}`.
    fn or(&self, name: &str, alt: &'a str) -> &'a str {
        match self.v(name) {
            "" => alt,
            s => s,
        }
    }
}

/// The reads the tail makes outside its rules, each the bash function it replaced.
pub trait Reads {
    /// wake_facts: "<wake>\t<cron>" of the row's transcript and plan.
    fn wakes(&self, c: &Cells) -> String;
    /// stopped_bucket: "<bucket>\t<stop minute>", None when the turn did not stop on its own line.
    fn stopped(&self, tx: &str, bucket: &str, red: &str, end: &str) -> Option<String>;
    /// edited_work_blockers: unlanded work in other repos the session edited, "" for none.
    fn edited(&self, cwd: &str, edited: &str, sid: &str) -> String;
    /// repo_prs: the store's PR list (JSON) of `repo`, "" when it cannot answer.
    fn repo_prs(&self, repo: &str) -> String;
    /// watch_wait_text over the row's queue lines.
    fn watch_wait(&self, item_of: &str, text: &str, items: &str) -> String;
    fn nudged(&self, sid: &str, fact: &str) -> bool;
    fn escalated(&self, sid: &str, fact: &str) -> bool;
    /// The close mark `$CLOSED/<sid>` exists.
    fn closed(&self, sid: &str) -> bool;
    fn labels(&self, sid: &str) -> String;
    /// critical_of: "<rows>\t<place>", "-\t-" for none.
    fn critical(&self, land: &str, irow: &str, gd: &str, pr: &str) -> String;
    /// pr_item: the PR body's `Item:` slug, "-" for none.
    fn pr_item(&self, gd: &str, pr: &str) -> String;
    /// The pass's one queue read, `$CACHE/qall`.
    fn queue(&self) -> String;
    /// resolve_project_name: the project a path belongs to.
    fn project_of(&self, path: &str) -> String;
    /// project_lookup: the key a name spells, None when none does.
    fn project_named(&self, name: &str) -> Option<String>;
    /// quiet_before over the pass's restored panes.
    fn quiet_before(&self, host: &str, pane: &str, since: &str) -> String;
}

/// An idle session this many minutes past its own stop line (an API Error, a resume that killed its
/// gate) is stopped, not working.
const API_ERROR_IDLE_MIN: i64 = 2; // mechanism: tells a turn that just ended from a stop

/// The settings the tail reads beside the cells.
pub struct Tail<'a> {
    pub rule: &'a Rule,
    /// The session asking about itself, "" for none.
    pub close_self: &'a str,
    /// BUCKET_FINISHED, the buckets of a session whose work is done.
    pub finished: &'a str,
}

/// bucket_step's answer: the bucket and blockers fact_step and emit_line read.
#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub bucket: String,
    pub fin: bool,
    pub blk: String,
    pub stopat: String,
    pub wake: String,
    pub cron: String,
}

fn int(s: &str) -> Option<i64> {
    s.trim().parse().ok()
}

/// `${s%% *}` and `${s#* }`.
fn first_word(s: &str) -> &str {
    s.split_once(' ').map_or(s, |(a, _)| a)
}
fn after_word(s: &str) -> &str {
    s.split_once(' ').map_or(s, |(_, b)| b)
}

/// A tab-separated pair as `IFS=$'\t' read -r a b` splits it.
fn pair(s: &str) -> (String, String) {
    match s.split_once('\t') {
        Some((a, b)) => (a.into(), b.into()),
        None => (s.into(), String::new()),
    }
}

/// The 28 session_bucket arguments, with positions 22 to 25 given.
fn facts(c: &Cells, p22: &str, p23: &str, p24: &str, p25: &str) -> Facts {
    let mut a: Vec<String> = CELLS[..BUCKET_ARGS]
        .iter()
        .map(|n| c.v(n).to_string())
        .collect();
    a.extend(
        [
            p22,
            p23,
            p24,
            p25,
            c.v("landers"),
            c.v("asked"),
            c.v("draft"),
        ]
        .map(String::from),
    );
    Facts::new(&a)
}

pub(super) const HELD: &str = "is still open with every phase done or queued";
/// An own item with work left and no ask of the session's to wait on (bucket.rs plan_blockers).
pub(super) const RUNS: &str = "is running here";
/// An own item that waits on the session's own ask (asks_text), the ask's id after it.
pub(super) const ASKED: &str = " waits on ask ";

/// The wake facts (an idle local session, or the one asking about itself), the
/// bucket, a parked ask's note, its finished flag, a turn stopped on its own line, the blockers,
/// unlanded work elsewhere, and an own item held open named failed, waiting on its watch or on an ask.
pub fn bucket_step(c: &Cells, qrow: &str, t: &Tail, r: &dyn Reads) -> Verdict {
    let (wake, cron) = wakes(c, t, r);
    let facts_now = facts(c, &cron, "-", c.v("carried"), &detached(c, &wake));
    let mut bucket = parked_note(c, bucket::session_bucket(&facts_now, t.rule));
    let mut fin = bucket::session_finished(&facts(c, "-", "-", "-", "-"), t.rule);
    let mut stopat = String::new();
    if let Some((stopped, at)) = stop_of(c, &bucket, fin, r) {
        if !stopped.is_empty() {
            bucket = stopped;
        }
        stopat = at;
    }
    let merged = prs_store::merged_prs(&format!("{}\n", c.v("prs")))
        .0
        .join("\n");
    let mut blk = bucket::work_blockers(c.v("askids"), &facts(c, "-", &merged, "-", "-"), t.rule)
        .trim_end_matches('\n')
        .to_string();
    let elsewhere = if c.v("host") == "-" && !c.v("edited").is_empty() {
        r.edited(c.v("cwd"), c.v("edited"), c.v("sid"))
    } else {
        String::new()
    };
    if !elsewhere.is_empty() {
        fin = false;
        let why = after_word(&elsewhere);
        blk = if blk.is_empty() {
            why.into()
        } else {
            format!("{blk}; {why}")
        };
        let word = first_word(&bucket);
        if word == "CHAT" || t.finished.split_whitespace().any(|f| f == word) {
            bucket = elsewhere.clone();
        }
    }
    let (blk, bucket) = held_open(c, qrow, blk, bucket, r);
    let waits: Vec<&str> = c
        .v("askfor")
        .split_whitespace()
        .filter(|w| reap_holds(c, qrow, w.split('=').next().unwrap_or(""), r))
        .collect();
    let blk = asks_text(&waits.join(" "), &blk);
    Verdict {
        bucket,
        fin,
        blk,
        stopat,
        wake,
        cron,
    }
}

/// The wake facts, "-" twice unless the session is local and idle past the bucket's idle minutes,
/// or is the one asking about itself.
fn wakes(c: &Cells, t: &Tail, r: &dyn Reads) -> (String, String) {
    let idle = int(c.v("idle")).is_some_and(|i| i >= t.rule.idle_min);
    if c.v("host") == "-" && (idle || c.v("sid") == t.close_self) {
        pair(&r.wakes(c))
    } else {
        ("-".into(), "-".into())
    }
}

/// `${dlive:+${wake/#-/none}}`: a live detached job's wake, its leading "-" read as "none".
fn detached(c: &Cells, wake: &str) -> String {
    if c.v("dlive").is_empty() {
        return String::new();
    }
    match wake.strip_prefix('-') {
        Some(rest) => format!("none{rest}"),
        None => wake.into(),
    }
}

/// A bucket whose every pending ask is parked says so, so the nudge does not chase the human.
fn parked_note(c: &Cells, bucket: String) -> String {
    let asks = int(c.v("asks")).filter(|a| *a > 0);
    match asks.zip(int(c.or("parkn", "0"))) {
        Some((a, p)) if p >= a => bucket.replacen(
            " pending ask(s)",
            " pending ask(s) parked for the human's later step",
            1,
        ),
        _ => bucket,
    }
}

/// stopped_bucket for an idle session past `API_ERROR_IDLE_MIN` with no live job and no finished flag:
/// "(bucket, stop minute)", None when it was not asked or the turn did not stop on its own line.
fn stop_of(c: &Cells, bucket: &str, fin: bool, r: &dyn Reads) -> Option<(String, String)> {
    let asked = c.v("status") == "idle"
        && c.v("hv") == "0"
        && c.v("ojob") != "agent"
        && !fin
        && int(c.v("idle")).is_some_and(|i| i >= API_ERROR_IDLE_MIN);
    if !asked {
        return None;
    }
    let stop = if c.v("host") == "-" {
        r.stopped(c.or("transcript", "-"), bucket, c.v("red"), "")
    } else {
        r.stopped("-", bucket, c.v("red"), c.v("wend"))
    };
    stop.map(|s| pair(&s))
}

/// An own item held open with every phase done or queued, in the blockers or the bucket: named
/// failed when its PR closed unmerged, else waiting on its watch when it waits on one.
fn held_open(
    c: &Cells,
    qrow: &str,
    blk: String,
    bucket: String,
    r: &dyn Reads,
) -> (String, String) {
    if !format!("{blk}{bucket}").contains(HELD) {
        return (blk, bucket);
    }
    let both = item_failed_text(c.v("bitem"), qrow, &format!("{blk}\x1f{bucket}"), r);
    let both = r.watch_wait(c.v("bitem"), &both, qrow);
    match both.split_once('\x1f') {
        Some((b, k)) => (b.into(), k.into()),
        None => (both.clone(), both),
    }
}

/// `text` with each own item that waits on the session's own ask (`askfor`, `<slug>=<ask id>` words) saying so
/// in place of running here or held open. Read as work left, it kept the window open until the human
/// answered, and the item left running/ only once the window closed: 12 sessions sat 5 to 6 days on
/// 2026-12-23. The answer needs no window: reap holds the item on the ask, which restarts it.
pub fn asks_text(askfor: &str, text: &str) -> String {
    text.split("; ")
        .map(|b| {
            askfor
                .split_whitespace()
                .filter_map(|w| w.split_once('='))
                .find(|(s, _)| {
                    b == format!("its item {s} {RUNS}") || b == format!("its item {s} {HELD}")
                })
                .map_or_else(
                    || b.to_string(),
                    |(s, id)| format!("its item {s}{ASKED}{id}"),
                )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Reap holds the running item `slug` on its ask once this window closes, by what settle.sh settle_item reads before
/// item_ask: a partial landing, or an item with no report, no merge and no PR but open ones. Any other settles on
/// its PR or report with the ask unread (a closed PR fails it, a merged one or a report ends it ok, phases left or not).
/// A recorded PR the store does not list counts as settled, and so does a merged PR of this checkout's branch the item
/// names in `branch:` alone (branch_pr records it): both keep the window.
fn reap_holds(c: &Cells, qrow: &str, slug: &str, r: &dyn Reads) -> bool {
    let Some(item) = running(qrow, slug).next() else {
        return false;
    };
    let field = |k: &str| item.at(k).as_str().unwrap_or("").to_string();
    if field("partial") == "yes" {
        return true;
    }
    let refs = item_prs(qrow, slug);
    let pushed = field("branch");
    let pushed = pushed.rsplit_once('@').map_or("", |(b, _)| b);
    let landed = !pushed.is_empty() && pushed == c.v("branch") && c.v("state") == "MERGED";
    let open = pr_states(&refs, r);
    field("report").is_empty()
        && field("merged").is_empty()
        && !(refs.is_empty() && landed)
        && refs
            .iter()
            .all(|p| open.iter().any(|(at, s)| at == p && s == "OPEN"))
}

/// The running items named `slug` in the row's queue lines.
fn running<'a>(qrow: &'a str, slug: &'a str) -> impl Iterator<Item = json::Value> + 'a {
    qrow.lines().filter_map(json::parse).filter(move |v| {
        v.at("state").as_str() == Some("running") && v.at("slug").as_str() == Some(slug)
    })
}

/// The PRs the running item `slug` records (`open_pr:` or `pr:`), each "<repo>#<n>" once.
fn item_prs(qrow: &str, slug: &str) -> Vec<String> {
    let mut refs: Vec<String> = running(qrow, slug)
        .flat_map(|v| {
            let open = v.at("open_pr").as_str().unwrap_or("").to_string();
            let pr = match v.at("pr") {
                json::Value::Null => String::new(),
                p => p.text(),
            };
            format!("{open} {pr}")
                .split(' ')
                .map(String::from)
                .collect::<Vec<_>>()
        })
        .filter(|s| is_ref(s))
        .collect();
    refs.sort();
    refs.dedup();
    refs
}

/// (PR, state) of each of `refs` the PR store lists.
fn pr_states(refs: &[String], r: &dyn Reads) -> Vec<(String, String)> {
    let mut repos: Vec<&str> = refs.iter().map(|s| ref_repo(s)).collect();
    repos.sort();
    repos.dedup();
    let mut seen: Vec<(String, String)> = Vec::new();
    for repo in repos {
        let Some(list) = json::parse(&r.repo_prs(repo)) else {
            continue;
        };
        for p in list.items() {
            let at = format!("{repo}#{}", p.at("number").text());
            if refs.contains(&at) {
                seen.push((at, p.at("state").text()));
            }
        }
    }
    seen
}

/// item_closed_pr: the comma list of the running item `slug`'s recorded PRs (item_prs) when the PR
/// store lists every one and each is CLOSED; else None. A store that
/// cannot answer or does not list a recorded PR yet, or a PR replaced by a merged one the item
/// also records (a landing train's), names none.
pub fn item_closed_pr(qrow: &str, slug: &str, r: &dyn Reads) -> Option<String> {
    let refs = item_prs(qrow, slug);
    if refs.is_empty() {
        return None;
    }
    let seen = pr_states(&refs, r);
    let mut named: Vec<&str> = seen.iter().map(|(r, _)| r.as_str()).collect();
    named.sort();
    named.dedup();
    (named.len() == refs.len() && seen.iter().all(|(_, s)| s == "CLOSED")).then(|| named.join(","))
}

/// item_failed_text: `text` with each own item held open with every phase done or queued whose
/// recorded PR closed unmerged (item_closed_pr) named as failed: its land never happened, so the
/// close verdict (close.rs only-item) must not hand it to close_items_sample to move done ok, and
/// the row reads STALLED on the fail (ar-8417: dotfiles-agent-49's PR #5233).
pub fn item_failed_text(item_of: &str, qrow: &str, text: &str, r: &dyn Reads) -> String {
    let own = item_of.strip_prefix("own:").unwrap_or("");
    let mut text = text.to_string();
    for s in own.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()) {
        let held = format!("its item {s} {HELD}");
        if !text.contains(&held) {
            continue;
        }
        if let Some(pr) = item_closed_pr(qrow, s, r) {
            text = text.replace(
                &held,
                &format!("its item {s} failed: its PR {pr} closed without merging"),
            );
        }
    }
    text
}

/// The fact a nudge is keyed on, whether it was nudged (or the session marked for
/// close) and escalated, and the bucket and blockers with a sibling repo's PR named the way GitHub
/// cross-references it, so the nudge says where it is.
pub struct Fact {
    pub bucket: String,
    pub blk: String,
    pub fact: String,
    pub nudged: bool,
    pub escalated: bool,
}

pub fn fact_step(c: &Cells, v: &Verdict, r: &dyn Reads) -> Fact {
    let (pr, xr) = (c.v("pr"), c.v("xr"));
    let (mut bucket, mut blk) = (v.bucket.clone(), v.blk.clone());
    if xr != "-" {
        let (from, to) = (format!("PR #{pr}"), format!("PR {xr}#{pr}"));
        bucket = bucket.replace(&from, &to);
        blk = blk.replace(&from, &to);
    }
    // An open PR's fact carries its head commit, so a push that is still red is a new fact and gets
    // a new nudge, while the same commit is never nudged twice. A conflict's fact carries the merge
    // base instead: a push that leaves it unresolved is the same fact. Carrying on is activity, not
    // a fact: a session flipping between busy and idle must never page twice.
    let mut fact = bucket
        .strip_suffix(", carrying on")
        .unwrap_or(&bucket)
        .to_string();
    if pr != "-" {
        fact = format!("{fact} @{}", c.v("branch"));
    }
    // One error is one fact (its minute), so a second one after a nudge restarted the session is
    // nudged again.
    if !v.stopat.is_empty() {
        fact = format!("{fact} at {}", v.stopat);
    }
    if bucket.ends_with(&format!("PR #{pr} conflicts with the default branch")) {
        fact = format!("{fact} base {}", crate::store::text::cut(c.v("fork"), 12));
    } else if c.v("state") == "OPEN" && c.v("oid") != "-" {
        fact = format!("{fact}@{}", crate::store::text::cut(c.v("oid"), 12));
    }
    let sid = c.v("sid");
    Fact {
        nudged: r.nudged(sid, &fact) || r.closed(sid),
        escalated: r.escalated(sid, &fact),
        bucket,
        blk,
        fact,
    }
}

/// wait_project: the project the session's queue gate lands in when it is not the session's own,
/// else "-": the project of `qrepo` (the queue wait's: an owner/repo other than the checkout's), else
/// of the worktree `qdir` the gate runs in. A landing line names the project the wait is in, so a
/// unity-core-playground PR gated from a dotfiles window reads as a unity-core-playground wait
/// (ar-9013), and so does one a unity-core session lands by `agent-land <N> --repo` (ar-10111).
pub fn wait_project(qdir: &str, cwd: &str, qrepo: &str, r: &dyn Reads) -> String {
    let named = match qrepo {
        "" | "-" => None,
        repo => r.project_named(repo).filter(|p| !p.is_empty()),
    };
    let gp = match named {
        Some(p) => p,
        None if qdir == "-" => return "-".into(),
        None => r.project_of(qdir),
    };
    if gp.is_empty() || gp == "_unscoped" || gp == r.project_of(cwd) {
        "-".into()
    } else {
        gp
    }
}

/// item_priority: the queue priority of item `slug` (its newest line in the pass's queue read), or
/// "-" when the read has no such item: the critical line offers the bump only to an item not
/// already urgent (ar-10113).
pub fn item_priority(queue: &str, slug: &str) -> String {
    if slug == "-" || slug.is_empty() {
        return "-".into();
    }
    queue
        .lines()
        .filter_map(json::parse)
        .rfind(|v| v.at("slug").as_str() == Some(slug))
        .map_or_else(
            || "-".into(),
            |v| match v.at("priority") {
                p if p.truthy() => p.text(),
                _ => "-".into(),
            },
        )
}

/// One column of the row's record: a cell as it is (`V`), a cell with its default when empty
/// (`Or`, `${name:-<alt>}`), a literal, or a fact the tail computed.
enum Col {
    V(&'static str),
    Or(&'static str, &'static str),
    Lit(&'static str),
    Word,
    Reason,
    Nudged,
    Escalated,
    Fin,
    Labels,
    Fact,
    Blk,
    PrsCell,
    Project,
    Wake,
    Crit,
    Quiet,
    Pit,
    WaitProject,
    Cpri,
}

/// emit_line's columns in their order; `Crit` is two (rows, place). The json view
/// (row.rs) reads them by index, so a column moves only with its readers.
const COLS: &[Col] = {
    use Col::*;
    &[
        Word,
        V("target"),
        V("sid"),
        V("cwd"),
        V("branch"),
        V("pr"),
        V("idle"),
        V("ctx"),
        V("planf"),
        Nudged,
        Reason,
        Or("pane", "-"),
        Escalated,
        Lit("-"),
        Or("dsp", "-"),
        V("pdone"),
        V("ptotal"),
        V("pnext"),
        Fin,
        V("behind"),
        V("conflicts"),
        V("state"),
        V("ci"),
        V("dirty"),
        V("ahead"),
        Labels,
        Or("status", "-"),
        V("age"),
        V("asks"),
        Fact,
        Blk,
        V("prs"),
        PrsCell,
        V("work"),
        V("jobs"),
        V("human"),
        V("parked"),
        V("compactions"),
        V("topic"),
        V("doing"),
        V("said"),
        V("gate"),
        V("test"),
        V("mh"),
        V("plj"),
        Or("acct", "-"),
        V("islugs"),
        V("irel"),
        V("irow"),
        V("iby"),
        Project,
        V("host"),
        Or("act", "-"),
        V("ownask"),
        V("inplan"),
        V("cwin"),
        Or("ojob", "-"),
        V("qwait"),
        V("qdepth"),
        V("prun"),
        V("pwq"),
        Wake,
        Crit,
        Or("shown", "0"),
        Or("mman", "0"),
        Quiet,
        V("qrepo"),
        V("qpr"),
        Or("mdl", "-"),
        Or("harn", "-"),
        Or("parkn", "0"),
        Pit,
        WaitProject,
        Cpri,
        Or("qslot", "-"),
        Or("iat", "-"),
    ]
};

/// The row's tab-separated record. A row with a critical path also carries the
/// priority of the item its bump would raise: the PR body's Item: slug, else the session's own.
pub fn emit_line(c: &Cells, v: &Verdict, f: &Fact, r: &dyn Reads) -> String {
    let (gd, pr) = (c.v("gd"), c.v("pr"));
    let crit = r.critical(c.v("land_wait"), c.v("irow"), gd, pr);
    let pit = r.pr_item(gd, pr);
    let cpri = if crit.split('\t').next() == Some("-") {
        "-".to_string()
    } else {
        let own = c.v("islugs").split(',').next().unwrap_or("");
        item_priority(&r.queue(), if pit != "-" { &pit } else { own })
    };
    let bit = |b: bool| if b { "1" } else { "0" }.to_string();
    let col = |k: &Col| -> String {
        match k {
            Col::V(n) => c.v(n).into(),
            Col::Or(n, alt) => c.or(n, alt).into(),
            Col::Lit(s) => (*s).into(),
            Col::Word => first_word(&f.bucket).into(),
            Col::Reason => after_word(&f.bucket).into(),
            Col::Nudged => bit(f.nudged),
            Col::Escalated => bit(f.escalated),
            Col::Fin => bit(v.fin),
            Col::Labels => r.labels(c.v("sid")),
            Col::Fact => f.fact.clone(),
            Col::Blk if f.blk.is_empty() => "-".into(),
            Col::Blk => f.blk.clone(),
            Col::PrsCell => prs_store::prs_cell(&format!("{}\n", c.v("prs")))
                .0
                .join("\n"),
            Col::Project => r.project_of(c.v("cwd")),
            Col::Wake => v.wake.clone(),
            Col::Crit => crit.clone(),
            Col::Quiet => {
                let pane = format!("{}/{}", first_of(c.v("target"), '/'), c.v("pane"));
                r.quiet_before(c.v("host"), &pane, c.v("since"))
            }
            Col::Pit => pit.clone(),
            Col::WaitProject => wait_project(c.v("qdir"), c.v("cwd"), c.v("qrepo"), r),
            Col::Cpri => cpri.clone(),
        }
    };
    COLS.iter().map(col).collect::<Vec<_>>().join("\t")
}

/// `${s%%<sep>*}`.
pub(super) fn first_of(s: &str, sep: char) -> &str {
    s.split_once(sep).map_or(s, |(a, _)| a)
}

/// The row's record from its cells: bucket_step, fact_step and emit_line in turn.
pub fn row_tail(c: &Cells, qrow: &str, t: &Tail, r: &dyn Reads) -> String {
    let v = bucket_step(c, qrow, t, r);
    let f = fact_step(c, &v, r);
    emit_line(c, &v, &f, r)
}

#[cfg(test)]
mod tests;
