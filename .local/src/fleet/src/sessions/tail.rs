//! A row's tail (collect.sh's collect_row, after its wait): the bucket, its finished flag, a
//! stopped turn and the blockers; the fact a nudge is keyed on and whether it was nudged or
//! escalated; and the row's tab-separated record. The row's earlier steps are still bash and hand
//! their locals over as `Cells`; the reads that touch a store or a file go through `Reads`, so the
//! rules here are tested on facts alone.

use super::bucket::{self, Facts, Rule};
use super::prs_store;
use crate::json;
use std::collections::HashMap;

/// The row locals the tail reads, by their bash names: `fleet-sessions store tail-cells` prints
/// them, so the bash call builds its words from this one list.
pub const CELLS: &[&str] = &[
    "host", "idle", "sid", "transcript", "started", "now", "phases", "pdone", "ptotal", "pq",
    "status", "plan", "asks", "hv", "bidle", "g", "dirty", "ahead", "pr", "state", "ci", "inpr",
    "red", "conflicts", "ojob", "names", "landed", "bitem", "wait_on", "carried", "dlive",
    "landers", "parkn", "wend", "askids", "prs", "cwd", "edited", "xr", "branch", "fork", "oid",
    "land_wait", "irow", "gd", "islugs", "target", "ctx", "planf", "pane", "dsp", "pnext",
    "behind", "work", "jobs", "human", "parked", "compactions", "topic", "doing", "said", "gate",
    "test", "mh", "plj", "acct", "irel", "iby", "act", "ownask", "inplan", "cwin", "qwait",
    "qdepth", "prun", "pwq", "shown", "mman", "since", "qrepo", "qpr", "mdl", "harn", "icanary",
    "qdir", "qslot", "iat", "age",
];

/// The row's locals, each `name=value` word of the call; every name of `CELLS` once, no other.
pub struct Cells<'a>(HashMap<&'a str, &'a str>);

impl<'a> Cells<'a> {
    pub fn parse(words: &'a [String]) -> Result<Cells<'a>, String> {
        let mut m = HashMap::new();
        for w in words {
            let Some((k, v)) = w.split_once('=') else {
                return Err(format!("cell {w:?} is not name=value"));
            };
            if !CELLS.contains(&k) {
                return Err(format!("no cell {k}"));
            }
            if m.insert(k, v).is_some() {
                return Err(format!("cell {k} given twice"));
            }
        }
        match CELLS.iter().find(|k| !m.contains_key(*k)) {
            Some(k) => Err(format!("cell {k} missing")),
            None => Ok(Cells(m)),
        }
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

/// The settings the tail reads beside the cells.
pub struct Tail<'a> {
    pub rule: &'a Rule,
    /// FLEET_API_ERROR_IDLE_MIN: an idle session this long past its own stop line is stopped.
    pub api_idle_min: i64,
    /// CLOSE_SELF, the session asking about itself, "" for none.
    pub close_self: &'a str,
}

/// collect_bucket's answer: the bucket and blockers collect_fact and collect_emit read.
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

/// `${s:0:n}`.
fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A tab-separated pair as `IFS=$'\t' read -r a b` splits it.
fn pair(s: &str) -> (String, String) {
    match s.split_once('\t') {
        Some((a, b)) => (a.into(), b.into()),
        None => (s.into(), String::new()),
    }
}

/// The 26 session_bucket arguments, with positions 22 to 25 given.
fn facts(c: &Cells, p22: &str, p23: &str, p24: &str, p25: &str) -> Facts {
    let mut a: Vec<String> = [
        "status", "plan", "asks", "hv", "bidle", "g", "dirty", "ahead", "pr", "state", "ci", "inpr",
        "red", "phases", "pq", "conflicts", "ojob", "names", "landed", "bitem", "wait_on",
    ]
    .iter()
    .map(|n| c.v(n).to_string())
    .collect();
    a.extend([p22, p23, p24, p25, c.v("landers")].map(String::from));
    Facts::new(&a)
}

const HELD: &str = "is still open with every phase done or queued";

/// collect_bucket: the wake facts (an idle local session, or the one asking about itself), the
/// bucket, a parked ask's note, its finished flag, a turn stopped on its own line, the blockers,
/// unlanded work elsewhere, and an own item held open named failed or waiting on its watch.
pub fn bucket_step(c: &Cells, qrow: &str, t: &Tail, r: &dyn Reads) -> Verdict {
    let local = c.v("host") == "-";
    let idle = int(c.v("idle"));
    let (mut wake, mut cron) = ("-".to_string(), "-".to_string());
    if local && (idle.is_some_and(|i| i >= t.rule.idle_min) || c.v("sid") == t.close_self) {
        (wake, cron) = pair(&r.wakes(c));
    }
    let detached = if c.v("dlive").is_empty() {
        String::new()
    } else {
        match wake.strip_prefix('-') {
            Some(rest) => format!("none{rest}"),
            None => wake.clone(),
        }
    };
    let mut bucket = bucket::session_bucket(
        &facts(c, &cron, "-", c.v("carried"), &detached),
        t.rule,
    );
    let asks = int(c.v("asks"));
    if asks.is_some_and(|a| a > 0) && int(c.or("parkn", "0")).zip(asks).is_some_and(|(p, a)| p >= a) {
        bucket = bucket.replacen(
            " pending ask(s)",
            " pending ask(s) parked for the human's later step",
            1,
        );
    }
    let mut fin = bucket::session_finished(&facts(c, "-", "-", "-", "-"), t.rule);
    let mut stopat = String::new();
    if c.v("status") == "idle"
        && c.v("hv") == "0"
        && c.v("ojob") != "agent"
        && !fin
        && idle.is_some_and(|i| i >= t.api_idle_min)
    {
        let stop = if local {
            r.stopped(c.or("transcript", "-"), &bucket, c.v("red"), "")
        } else {
            r.stopped("-", &bucket, c.v("red"), c.v("wend"))
        };
        if let Some(s) = stop {
            let (stopped, at) = pair(&s);
            if !stopped.is_empty() {
                bucket = stopped;
            }
            stopat = at;
        }
    }
    let merged = prs_store::merged_prs(&format!("{}\n", c.v("prs"))).0.join("\n");
    let mut blk = bucket::work_blockers(
        c.v("askids"),
        &facts(c, "-", &merged, "-", "-"),
        t.rule,
    )
    .trim_end_matches('\n')
    .to_string();
    let elsewhere = if local && !c.v("edited").is_empty() {
        r.edited(c.v("cwd"), c.v("edited"), c.v("sid"))
    } else {
        String::new()
    };
    if !elsewhere.is_empty() {
        fin = false;
        let why = after_word(&elsewhere);
        blk = if blk.is_empty() { why.into() } else { format!("{blk}; {why}") };
        if matches!(first_word(&bucket), "DONE" | "LANDED" | "CHAT") {
            bucket = elsewhere.clone();
        }
    }
    if format!("{blk}{bucket}").contains(HELD) {
        let both = item_failed_text(c.v("bitem"), qrow, &format!("{blk}\x1f{bucket}"), r);
        let both = r.watch_wait(c.v("bitem"), &both, qrow);
        match both.split_once('\x1f') {
            Some((b, k)) => (blk, bucket) = (b.into(), k.into()),
            None => (blk, bucket) = (both.clone(), both),
        }
    }
    Verdict {
        bucket,
        fin,
        blk,
        stopat,
        wake,
        cron,
    }
}

/// item_closed_pr: the comma list of the running item `slug`'s recorded PRs (`open_pr:` or `pr:`,
/// "<repo>#<n>") when the PR store lists every one and each is CLOSED; else None. A store that
/// cannot answer or does not list a recorded PR yet, or a PR replaced by a merged one the item
/// also records (a landing train's), names none.
pub fn item_closed_pr(qrow: &str, slug: &str, r: &dyn Reads) -> Option<String> {
    let mut refs: Vec<String> = qrow
        .lines()
        .filter_map(json::parse)
        .filter(|v| v.at("state").as_str() == Some("running") && v.at("slug").as_str() == Some(slug))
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
    if refs.is_empty() {
        return None;
    }
    let mut repos: Vec<&str> = refs.iter().map(|s| s.rsplit_once('#').map_or(s.as_str(), |(r, _)| r)).collect();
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
    let mut named: Vec<&str> = seen.iter().map(|(r, _)| r.as_str()).collect();
    named.sort();
    named.dedup();
    (named.len() == refs.len() && seen.iter().all(|(_, s)| s == "CLOSED")).then(|| named.join(","))
}

/// `^[^#]+#[0-9]+$`.
fn is_ref(s: &str) -> bool {
    s.rsplit_once('#').is_some_and(|(repo, n)| {
        !repo.is_empty()
            && !repo.contains('#')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// item_failed_text: `text` with each own item held open with every phase done or queued whose
/// recorded PR closed unmerged (item_closed_pr) named as failed: its land never happened, so the
/// close verdict (CLOSE_JQ only-item) must not hand it to close_items_sample to move done ok, and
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
            text = text.replace(&held, &format!("its item {s} failed: its PR {pr} closed without merging"));
        }
    }
    text
}

/// collect_fact: the fact a nudge is keyed on, whether it was nudged (or the session marked for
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
    let mut fact = bucket.strip_suffix(", carrying on").unwrap_or(&bucket).to_string();
    if pr != "-" {
        fact = format!("{fact} @{}", c.v("branch"));
    }
    // One error is one fact (its minute), so a second one after a nudge restarted the session is
    // nudged again.
    if !v.stopat.is_empty() {
        fact = format!("{fact} at {}", v.stopat);
    }
    if bucket == format!("STALLED PR #{pr} conflicts with the default branch") {
        fact = format!("{fact} base {}", head(c.v("fork"), 12));
    } else if c.v("state") == "OPEN" && c.v("oid") != "-" {
        fact = format!("{fact}@{}", head(c.v("oid"), 12));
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
/// else "-": the project of `qrepo` (queue-wait's: an owner/repo other than the checkout's), else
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
        .filter(|v| v.at("slug").as_str() == Some(slug))
        .last()
        .map_or_else(
            || "-".into(),
            |v| match v.at("priority") {
                p if p.truthy() => p.text(),
                _ => "-".into(),
            },
        )
}

/// collect_emit: the row's tab-separated record. A row with a critical path also carries the
/// priority of the item its bump would raise: the PR body's Item: slug, else the session's own.
pub fn emit_line(c: &Cells, v: &Verdict, f: &Fact, r: &dyn Reads) -> String {
    let (gd, pr) = (c.v("gd"), c.v("pr"));
    let crit = r.critical(c.v("land_wait"), c.v("irow"), gd, pr);
    let pit = r.pr_item(gd, pr);
    let mut cpri = "-".to_string();
    if crit.split('\t').next() != Some("-") {
        let slug = if pit != "-" {
            pit.as_str()
        } else {
            c.v("islugs").split(',').next().unwrap_or("")
        };
        cpri = item_priority(&r.queue(), slug);
    }
    let prs = c.v("prs");
    let prs_cell = prs_store::prs_cell(&format!("{prs}\n")).0.join("\n");
    let target = c.v("target");
    let pane_key = format!("{}/{}", first_of(target, '/'), c.v("pane"));
    let bit = |b: bool| if b { "1" } else { "0" };
    let fields: Vec<String> = vec![
        first_word(&f.bucket).into(),
        target.into(),
        c.v("sid").into(),
        c.v("cwd").into(),
        c.v("branch").into(),
        pr.into(),
        c.v("idle").into(),
        c.v("ctx").into(),
        c.v("planf").into(),
        bit(f.nudged).into(),
        after_word(&f.bucket).into(),
        c.or("pane", "-").into(),
        bit(f.escalated).into(),
        "-".into(),
        c.or("dsp", "-").into(),
        c.v("pdone").into(),
        c.v("ptotal").into(),
        c.v("pnext").into(),
        bit(v.fin).into(),
        c.v("behind").into(),
        c.v("conflicts").into(),
        c.v("state").into(),
        c.v("ci").into(),
        c.v("dirty").into(),
        c.v("ahead").into(),
        r.labels(c.v("sid")),
        c.or("status", "-").into(),
        c.v("age").into(),
        c.v("asks").into(),
        f.fact.clone(),
        if f.blk.is_empty() { "-".into() } else { f.blk.clone() },
        prs.into(),
        prs_cell,
        c.v("work").into(),
        c.v("jobs").into(),
        c.v("human").into(),
        c.v("parked").into(),
        c.v("compactions").into(),
        c.v("topic").into(),
        c.v("doing").into(),
        c.v("said").into(),
        c.v("gate").into(),
        c.v("test").into(),
        c.v("mh").into(),
        c.v("plj").into(),
        c.or("acct", "-").into(),
        c.v("islugs").into(),
        c.v("irel").into(),
        c.v("irow").into(),
        c.v("iby").into(),
        r.project_of(c.v("cwd")),
        c.v("host").into(),
        c.or("act", "-").into(),
        c.v("ownask").into(),
        c.v("inplan").into(),
        c.v("cwin").into(),
        c.or("ojob", "-").into(),
        c.v("qwait").into(),
        c.v("qdepth").into(),
        c.v("prun").into(),
        c.v("pwq").into(),
        v.wake.clone(),
        crit,
        c.or("shown", "0").into(),
        c.or("mman", "0").into(),
        r.quiet_before(c.v("host"), &pane_key, c.v("since")),
        c.v("qrepo").into(),
        c.v("qpr").into(),
        c.or("mdl", "-").into(),
        c.or("harn", "-").into(),
        c.or("parkn", "0").into(),
        c.or("icanary", "-").into(),
        pit,
        wait_project(c.v("qdir"), c.v("cwd"), c.v("qrepo"), r),
        cpri,
        c.or("qslot", "-").into(),
        c.or("iat", "-").into(),
    ];
    fields.join("\t")
}

/// `${s%%<sep>*}`.
fn first_of(s: &str, sep: char) -> &str {
    s.split_once(sep).map_or(s, |(a, _)| a)
}

/// The row's record from its cells: collect_bucket, collect_fact and collect_emit in turn.
pub fn row_tail(c: &Cells, qrow: &str, t: &Tail, r: &dyn Reads) -> String {
    let v = bucket_step(c, qrow, t, r);
    let f = fact_step(c, &v, r);
    emit_line(c, &v, &f, r)
}

#[cfg(test)]
#[path = "tail_tests.rs"]
mod tests;
