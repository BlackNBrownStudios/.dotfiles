//! git's `item` merge driver for a queue item (`store-sync merge-item`), which settle_closes and a requeue
//! ([`super::twins`]) also call, leaving the result in `ours`.
//!
//! A clean text merge stands. Two closes with different statuses keep the higher of ok > cancelled > failed whole,
//! and sync.log names it: a failed is a reaper reading a stale copy (ar-4091), and an ok records work that happened,
//! so it stands over a cancel (ar-3439). That needs both sides to have moved `status:` off the base; a re-close of a
//! closed item goes by key. Otherwise the header (each `key: value` line before the first `---`) merges by key
//! ([`header`]) and the rest as text, two `## Comments` appends both kept ([`comments`]), so two hosts that set different keys both keep theirs. What no rule settles (a
//! key, or the body) keeps this side's value of that alone and the other copy as a lost file ([`super::keep_ours`]).
//! Why by key: a queued copy kept whole under running/ dropped the run's session:, host: and started: over one
//! clash on model: (canary-bnb-money-thousands, 2026-12-22, ar-11239). A header no key merge reads (a repeated key,
//! a line that is not `key: value`, no `---`) keeps this side whole; an empty base, both sides adding it, is fine.

use std::collections::HashMap;
use std::path::Path;

use super::{keep_ours, merge_file, Ctx};
use crate::text::records;

/// The driver: 0 with the merge in `ours`, 1 when it could not be written.
pub fn merge(ctx: &Ctx, base: &Path, ours: &Path, theirs: &Path, path: &str) -> i32 {
    if let Some(m) = merge_file(base, ours, theirs) {
        return i32::from(std::fs::write(ours, m).is_err());
    }
    let read = |f: &Path| std::fs::read(f).unwrap_or_default();
    let (b, o, t) = (read(base), read(ours), read(theirs));
    let (bs, os, ts) = (text(&b), text(&o), text(&t));
    if let Some(rc) = two_closes(ctx, ours, &t, &bs, &os, &ts, path) {
        return rc;
    }
    let fenced = |s: &str| records(s).any(|l| l == "---");
    let h = (fenced(&os) && fenced(&ts) && (b.is_empty() || fenced(&bs)))
        .then(|| header(&bs, &os, &ts, move_key(path)))
        .flatten();
    let Some(mut h) = h else {
        return keep_ours(ctx, theirs, path, "");
    };
    let Some(d) = ctx.scratch() else { return 1 };
    let rest = |n: &str, s: &str| {
        let p = d.join(n);
        std::fs::write(&p, rest_of(s)).ok().map(|_| p)
    };
    let (Some(r1), Some(r2), Some(r3)) = (rest("b", &bs), rest("o", &os), rest("t", &ts)) else {
        return 1;
    };
    let body = merge_file(&r1, &r2, &r3)
        .or_else(|| comments(&rest_of(&bs), &rest_of(&os), &rest_of(&ts)).map(String::into_bytes))
        .unwrap_or_else(|| {
            h.clash.push_str(" body");
            rest_of(&os).into_bytes()
        });
    if !h.won.is_empty() {
        ctx.log(false, &format!("merge-item: {path} {}", h.won.join(";")));
    }
    let mut out = h.out.into_bytes();
    out.extend_from_slice(&body);
    if std::fs::write(ours, out).is_err() {
        return 1;
    }
    if h.clash.is_empty() {
        0
    } else {
        keep_ours(ctx, theirs, path, &h.clash)
    }
}

/// A body both sides only appended `## Comments` lines to: the base, then both sides' new lines in order, this
/// side's first on a tie and a line both added once. A base with no block yet takes the one both sides opened, a
/// blank line and the heading (bk-417, 2027-01-01, ar-12866). None otherwise, so a body edit stays a clash.
/// The new lines are `agent-queue comment` lines, `<UTC time> <author>: <text>` (setverbs.rs with_comment),
/// whose fixed-width stamps sort by time. Why: a coordinator and the item's session commented on ar-12318 11 s apart
/// on two hosts, and the text merge kept one as a lost copy (2026-12-30, ar-10911).
fn comments(b: &str, o: &str, t: &str) -> Option<String> {
    let (mut b, o, t): (Vec<&str>, Vec<&str>, Vec<&str>) = (
        records(b).collect(),
        records(o).collect(),
        records(t).collect(),
    );
    if !b.contains(&"## Comments") {
        while b.last() == Some(&"") {
            b.pop();
        }
        b.extend(["", "## Comments"]);
    }
    if !o.starts_with(&b) || !t.starts_with(&b) {
        return None;
    }
    let (mut o, mut t) = (&o[b.len()..], &t[b.len()..]);
    let mut out = b;
    while let Some(x) = match (o.split_first(), t.split_first()) {
        (Some((x, ro)), Some((y, rt))) if x <= y => {
            (o, t) = (ro, if x == y { rt } else { t });
            Some(*x)
        }
        (_, Some((y, rt))) => {
            t = rt;
            Some(*y)
        }
        (Some((x, ro)), None) => {
            o = ro;
            Some(*x)
        }
        (None, None) => None,
    } {
        out.push(x);
    }
    Some(out.iter().map(|l| format!("{l}\n")).collect())
}

/// Two closes with different statuses, both moved off the base: the higher kept whole in `ours` (`t` is the
/// other side's bytes) and sync.log names it. None when that rule does not apply.
fn two_closes(
    ctx: &Ctx,
    ours: &Path,
    t: &[u8],
    bs: &str,
    os: &str,
    ts: &str,
    path: &str,
) -> Option<i32> {
    let (sb, so, st) = (status_of(bs), status_of(os), status_of(ts));
    let (ro, rt) = (close_rank(&so), close_rank(&st));
    if !(ro > 0 && rt > 0 && ro != rt && so != sb && st != sb) {
        return None;
    }
    if ro < rt && std::fs::write(ours, t).is_err() {
        return Some(1);
    }
    let kept = if ro > rt { &so } else { &st };
    ctx.log(
        false,
        &format!("merge-item: {path} closed {so} here and {st} there; kept the {kept} close whole"),
    );
    Some(0)
}

/// The move stamp of the state dir `path` sits in: `started` in running/, `review` in review/, else none.
fn move_key(path: &str) -> &'static str {
    if path.starts_with("queue/running/") {
        "started"
    } else if path.starts_with("queue/review/") {
        "review"
    } else {
        ""
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Every `status: ` value before the first `---`, one a line (`sed -n '/^---$/q;s/^status: //p'`).
fn status_of(s: &str) -> String {
    let v: Vec<&str> = records(s)
        .take_while(|l| *l != "---")
        .filter_map(|l| l.strip_prefix("status: "))
        .collect();
    v.join("\n")
}

fn close_rank(s: &str) -> u8 {
    match s {
        "ok" => 3,
        "cancelled" => 2,
        "failed" => 1,
        _ => 0,
    }
}

/// From the first `---` line to the end (`sed -n '/^---$/,$p'`).
fn rest_of(s: &str) -> String {
    let mut at = 0;
    for l in s.split_inclusive('\n') {
        if l.strip_suffix('\n').unwrap_or(l) == "---" {
            return s[at..].to_string();
        }
        at += l.len();
    }
    String::new()
}

/// A merged header: its lines, what sync.log says of a rule's pick, and the keys none settled (` key:` each).
#[derive(Debug, PartialEq)]
pub struct Header {
    pub out: String,
    pub won: Vec<String>,
    pub clash: String,
}

/// One side's header: each key's whole line, and the keys in order. None on a repeated key or a bad line.
fn keys(s: &str) -> Option<(HashMap<&str, &str>, Vec<&str>)> {
    let (mut v, mut order) = (HashMap::new(), Vec::new());
    for l in records(s).take_while(|l| *l != "---") {
        let k = l
            .split_once(':')
            .map(|(k, _)| k)
            .filter(|k| !k.is_empty() && !k.contains(char::is_whitespace))?;
        if v.insert(k, l).is_some() {
            return None;
        }
        order.push(k);
    }
    Some((v, order))
}

/// The three headers by side: 1 base, 2 ours, 3 theirs; each key's whole line.
struct Sides<'a>([HashMap<&'a str, &'a str>; 3]);

impl<'a> Sides<'a> {
    fn val(&self, s: usize, k: &str) -> Option<&'a str> {
        self.0[s - 1].get(k).copied()
    }
    fn moved(&self, s: usize, k: &str) -> bool {
        self.val(s, k).is_some_and(|x| Some(x) != self.val(1, k))
    }
    fn twoway(&self, k: &str) -> bool {
        self.moved(2, k) && self.moved(3, k) && self.val(2, k) != self.val(3, k)
    }
}

fn here(s: bool) -> &'static str {
    if s {
        "here"
    } else {
        "there"
    }
}

/// The side rules 1 to 4 pick: whether one picked, which (2 ours, 3 theirs, 2 when none), the key rule 4
/// went by, and whether this side is the mover.
struct Pick {
    picked: bool,
    side: usize,
    by: &'static str,
    ro: bool,
}

/// Rules 1 to 4 of [`header`], each pick's sync.log words pushed on `won`.
fn pick(s: &Sides, mk: &str, won: &mut Vec<String>) -> Pick {
    let (mut ro, mut rt) = (s.moved(2, "requeued"), s.moved(3, "requeued"));
    let mut e = 0;
    if let (true, true, Some(x), Some(y)) = (ro, rt, s.val(2, "requeued"), s.val(3, "requeued")) {
        if x != y && x.ends_with('Z') && y.ends_with('Z') && x.len() == y.len() {
            e = if x > y { 2 } else { 3 };
            won.push(format!(
                "requeued on two hosts; kept the later requeued: stamp's keys, the one {}",
                here(e == 2)
            ));
        }
    }
    if !ro && !rt {
        (ro, rt) = (s.moved(2, "status"), s.moved(3, "status"));
        if let (true, true, Some(x), Some(y)) = (ro, rt, s.val(2, "finished"), s.val(3, "finished"))
        {
            if s.val(2, "status") == s.val(3, "status") && x != y {
                e = if x < y { 2 } else { 3 };
            }
        }
    }
    if let (false, false, Some(x), Some(y)) = (ro, rt, s.val(2, mk), s.val(3, mk)) {
        if !mk.is_empty() && x != y {
            e = if x > y { 2 } else { 3 };
            won.push(format!(
                "moved to one state on two hosts; kept the later {mk}: stamp's keys, the one {}",
                here(e == 2)
            ));
        }
    }
    let mut by = "";
    for k in ["review", "started", "session"] {
        if e != 0 || ro != rt {
            break;
        }
        if s.moved(2, k) != s.moved(3, k) {
            (ro, rt, by) = (s.moved(2, k), !s.moved(2, k), k);
        }
    }
    let picked = e != 0 || ro != rt;
    let side = if !picked || (if e != 0 { e == 2 } else { ro }) {
        2
    } else {
        3
    };
    Pick {
        picked,
        side,
        by,
        ro,
    }
}

/// The header of a queue item merged by key. A key one side changed takes that value. One set two ways takes a
/// side's, by the first rule that picks one:
/// 1. Requeue: the side that alone changed `requeued:` (ar-3010); of two requeues the later stamp (p59, ar-3439).
/// 2. Close: the side that alone changed `status:` (ar-4219); of two closes to one status the earlier `finished:`,
///    the item's real close (hc-1128, ucp-4472, ar-3439).
/// 3. Two moves to one state: the later move stamp (`mk`: `started:` in running/, `review:` in review/; ar-9053).
/// 4. One move: the side that alone set `review:`, else `started:`, else `session:`: it ran the item, the other
///    edited the copy that run had left (ar-11239).
/// 5. `landed_by:` and `sessions:`, append-only lists, keep both sides' entries, this side's first, where rules 1 to
///    3 pick no side (ucp-4732, ar-10030).
/// 6. `open_pr:` cleared on one side and pointed at another PR on the other keeps the PR where no rule above picks
///    a side (ar-11381, ar-11511); the clear stands when its side's `pr:` or `landed_by:` names that PR.
///
/// `pr:` and `merged:` pair by position, so when either is set two ways both come from one side, the picked one or
/// this one; a `merged:` dropped so is a clash when it holds a commit the kept side does not. Else this side's value
/// stands and the key is a clash. Stamps are fixed-width UTC, so their strings sort by time.
/// None when a side's header is not `key: value` lines.
pub fn header(base: &str, ours: &str, theirs: &str, mk: &str) -> Option<Header> {
    let (b, _) = keys(base)?;
    let (o, oo) = keys(ours)?;
    let (t, to) = keys(theirs)?;
    let s = Sides([b, o, t]);
    let mut won = Vec::new();
    let p = pick(&s, mk, &mut won);
    let pair = s.twoway("pr") || s.twoway("merged");
    let mut acc = Acc::default();
    let mut seen = std::collections::HashSet::new();
    for k in oo.into_iter().chain(to).filter(|k| seen.insert(*k)) {
        if let Some(r) = key_line(&s, k, &p, pair, &mut acc, &mut won) {
            acc.out += &r;
            acc.out.push('\n');
        }
    }
    if !acc.took.is_empty() {
        won.push(format!(
            "moved {} ({}:) and edited on the other side; kept the move's{}",
            here(p.ro),
            p.by,
            acc.took
        ));
    }
    if !acc.un.is_empty() {
        won.push(format!(
            "set{} two ways; kept every entry of both sides",
            acc.un
        ));
    }
    Some(Header {
        out: acc.out,
        won,
        clash: acc.lost,
    })
}

/// The merged header so far, and the keys each kind of settle took (` key:` each).
#[derive(Default)]
struct Acc {
    out: String,
    lost: String,
    took: String,
    un: String,
}

/// Key `k`'s merged line, or None when it goes; what settled it is added to `acc` and `won`.
fn key_line(
    s: &Sides,
    k: &str,
    p: &Pick,
    pair: bool,
    acc: &mut Acc,
    won: &mut Vec<String>,
) -> Option<String> {
    let (bv, ov, tv) = (s.val(1, k), s.val(2, k), s.val(3, k));
    let union = ov
        .zip(tv)
        .filter(|_| (k == "landed_by" || k == "sessions") && (!p.picked || !p.by.is_empty()));
    if pair && (k == "pr" || k == "merged") {
        let other = 5 - p.side;
        if s.moved(other, k) && lacks(s, k, other, p.side) && (!p.picked || k == "merged") {
            acc.lost += &format!(" {k}:");
        }
        s.val(p.side, k).map(str::to_string)
    } else if ov == tv || tv == bv {
        ov.map(str::to_string)
    } else if ov == bv {
        tv.map(str::to_string)
    } else if let Some((ours, theirs)) = union {
        acc.un += &format!(" {k}:");
        Some(union_line(k, [ours, theirs]))
    } else if p.picked {
        if !p.by.is_empty() {
            acc.took += &format!(" {k}:");
        }
        s.val(p.side, k).map(str::to_string)
    } else if k == "open_pr" && blank(ov) != blank(tv) {
        open_pr(s, won)
    } else {
        acc.lost += &format!(" {k}:");
        ov.map(str::to_string)
    }
}

/// Both sides' entries of list key `k`, this side's first, each once.
fn union_line(k: &str, sides: [&str; 2]) -> String {
    let mut all: Vec<&str> = Vec::new();
    for x in sides.into_iter().flat_map(|l| {
        let (_, v) = l.split_once(':').expect("an item line is <key>: <value>");
        v.split_whitespace()
    }) {
        if !all.contains(&x) {
            all.push(x);
        }
    }
    format!("{k}: {}", all.join(" "))
}

/// Rule 6: `open_pr:` cleared on one side and set on the other keeps the PR, unless the clearing side lists it.
fn open_pr(s: &Sides, won: &mut Vec<String>) -> Option<String> {
    let k = "open_pr";
    let c = if blank(s.val(2, k)) { 2 } else { 3 };
    let mut r = s.val(5 - c, k);
    let mut said = r
        .map_or("", |l| l.split_once(':').map_or(l, |(_, v)| v).trim())
        .to_string();
    if lists(s, c, &said) {
        r = s.val(c, k);
        said = format!("the clear, as that side landed {said}");
    }
    won.push(format!(
        "open_pr: cleared {} and set on the other side; kept {said}",
        here(c == 2)
    ));
    r.map(str::to_string)
}

fn blank(x: Option<&str>) -> bool {
    x.is_none_or(|l| l.split_once(':').is_none_or(|(_, v)| v.trim().is_empty()))
}

fn words(x: Option<&str>) -> Vec<&str> {
    x.map_or(Vec::new(), |l| l.split_whitespace().collect())
}

fn has(x: Option<&str>, w: &str) -> bool {
    x.is_some_and(|l| format!("{l} ").contains(w))
}

/// Side `s`'s `pr:` or `landed_by:` names PR `r`.
fn lists(s: &Sides, c: usize, r: &str) -> bool {
    has(s.val(c, "pr"), &format!(" {r} ")) || has(s.val(c, "landed_by"), &format!("={r} "))
}

/// Side `from`'s value of `k` holds a word past the first that side `into`'s lacks.
fn lacks(s: &Sides, k: &str, from: usize, into: usize) -> bool {
    words(s.val(from, k))
        .iter()
        .skip(1)
        .any(|x| !has(s.val(into, k), &format!(" {x} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(b: &str, o: &str, t: &str, mk: &str) -> Header {
        header(b, o, t, mk).expect("a header")
    }

    #[test]
    fn a_key_each_side_set_keeps_both_and_a_bad_header_reads_none() {
        let r = h("a: 1\n---\n", "a: 1\nb: 2\n---\n", "a: 1\nc: 3\n---\n", "");
        assert_eq!(
            r,
            Header {
                out: "a: 1\nb: 2\nc: 3\n".into(),
                won: vec![],
                clash: String::new()
            }
        );
        assert_eq!(header("", "a: 1\na: 2\n---\n", "a: 1\n", ""), None);
        assert_eq!(header("", "no colon\n---\n", "a: 1\n", ""), None);
        assert_eq!(header("", ": x\n---\n", "a: 1\n", ""), None);
        assert_eq!(header("", "a b: x\n---\n", "a: 1\n", ""), None);
    }

    #[test]
    fn a_key_set_two_ways_with_no_rule_keeps_this_side_and_is_a_clash() {
        let r = h("model: a\n", "model: b\n", "model: c\n", "");
        assert_eq!(
            (r.out.as_str(), r.clash.as_str()),
            ("model: b\n", " model:")
        );
    }

    #[test]
    fn the_later_of_two_requeues_wins_its_keys() {
        let b = "requeued: 2026-12-01T00:00:00Z\nnote: a\n";
        let o = "requeued: 2026-12-02T00:00:00Z\nnote: b\n";
        let t = "requeued: 2026-12-03T00:00:00Z\nnote: c\n";
        let r = h(b, o, t, "");
        assert_eq!(r.out, "requeued: 2026-12-03T00:00:00Z\nnote: c\n");
        assert_eq!(
            r.won,
            vec!["requeued on two hosts; kept the later requeued: stamp's keys, the one there"]
        );
        assert_eq!(r.clash, "");
    }

    #[test]
    fn the_side_that_alone_requeued_or_closed_wins() {
        let r = h(
            "model: a\n",
            "model: b\nrequeued: 2026-12-02T00:00:00Z\n",
            "model: c\n",
            "",
        );
        assert_eq!(r.out, "model: b\nrequeued: 2026-12-02T00:00:00Z\n");
        let r = h(
            "status: x\nmodel: a\n",
            "status: x\nmodel: b\n",
            "status: ok\nmodel: c\n",
            "",
        );
        assert_eq!(
            (r.out.as_str(), r.clash.as_str()),
            ("status: ok\nmodel: c\n", "")
        );
    }

    #[test]
    fn two_closes_to_one_status_keep_the_earlier_finished() {
        let b = "status: \n";
        let o = "status: ok\nfinished: 2026-12-02T00:00:00Z\npr: a#2\n";
        let t = "status: ok\nfinished: 2026-12-01T00:00:00Z\npr: a#1\n";
        let r = h(b, o, t, "");
        assert_eq!(
            r.out,
            "status: ok\nfinished: 2026-12-01T00:00:00Z\npr: a#1\n"
        );
        assert_eq!(r.clash, "");
    }

    #[test]
    fn two_moves_to_one_state_keep_the_later_stamp() {
        let o = "started: 2026-12-02T00:00:00Z\nsession: s1\n";
        let t = "started: 2026-12-03T00:00:00Z\nsession: s2\n";
        let r = h("", o, t, "started");
        assert_eq!(r.out, t);
        assert_eq!(r.won, vec!["moved to one state on two hosts; kept the later started: stamp's keys, the one there"]);
    }

    #[test]
    fn the_side_that_ran_the_item_wins_the_copy_the_other_edited_ar_11239() {
        let b = "model: a\n";
        let o = "model: b\n";
        let t = "model: c\nstarted: 2026-12-03T00:00:00Z\nsession: s\nhost: h\n";
        let r = h(b, o, t, "started");
        assert_eq!(
            r.out,
            "model: c\nstarted: 2026-12-03T00:00:00Z\nsession: s\nhost: h\n"
        );
        assert_eq!(
            r.won,
            vec!["moved there (started:) and edited on the other side; kept the move's model:"]
        );
        assert_eq!(r.clash, "");
    }

    #[test]
    fn landed_by_and_sessions_set_two_ways_keep_every_entry() {
        let b = "sessions: a\nlanded_by: s=x#1\n";
        let o = "sessions: a b\nlanded_by: s=x#1 t=x#2\n";
        let t = "sessions: a c\nlanded_by: s=x#1 u=x#3\n";
        let r = h(b, o, t, "");
        assert_eq!(r.out, "sessions: a b c\nlanded_by: s=x#1 t=x#2 u=x#3\n");
        assert_eq!(
            r.won,
            vec!["set sessions: landed_by: two ways; kept every entry of both sides"]
        );
    }

    #[test]
    fn an_open_pr_cleared_on_one_side_keeps_the_other_pr_unless_that_side_landed_it() {
        let b = "open_pr: x#1\n";
        let r = h(b, "open_pr: \n", "open_pr: x#2\n", "");
        assert_eq!(r.out, "open_pr: x#2\n");
        assert_eq!(
            r.won,
            vec!["open_pr: cleared here and set on the other side; kept x#2"]
        );
        let r = h(b, "open_pr: \npr: x#2\n", "open_pr: x#2\n", "");
        assert_eq!(r.out, "open_pr: \npr: x#2\n");
        assert_eq!(r.won, vec!["open_pr: cleared here and set on the other side; kept the clear, as that side landed x#2"]);
    }

    #[test]
    fn pr_and_merged_pair_by_side_and_a_dropped_commit_is_a_clash() {
        let b = "pr: x#1\nmerged: aaa\n";
        let o = "pr: x#1 x#2\nmerged: aaa bbb\n";
        let t = "pr: x#1 x#3\nmerged: aaa ccc\n";
        let r = h(b, o, t, "");
        assert_eq!(r.out, o);
        assert_eq!(r.clash, " pr: merged:");
    }

    #[test]
    fn the_rest_starts_at_the_first_fence_and_status_reads_the_header_alone() {
        assert_eq!(rest_of("a: 1\n---\nbody\n---\n"), "---\nbody\n---\n");
        assert_eq!(rest_of("a: 1\n"), "");
        assert_eq!(status_of("status: ok\n---\nstatus: failed\n"), "ok");
        assert_eq!(close_rank("ok"), 3);
        assert_eq!(close_rank("ok\nok"), 0);
    }

    fn repo() -> (fleet_base::test_util::Scratch, Ctx) {
        let d = fleet_base::test_util::Scratch::new("merge-item");
        agent_core::git_fixture::git(&*d, &["init", "-q"]);
        let ctx = Ctx {
            store: d.to_path_buf(),
            sync_dir: d.join(".sync"),
            host: "h".into(),
            name: "agent".into(),
        };
        (d, ctx)
    }

    fn run(ctx: &Ctx, b: &str, o: &str, t: &str, path: &str) -> (i32, String, String) {
        let dir = ctx.store.join("f");
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str, s: &str| {
            let f = dir.join(n);
            std::fs::write(&f, s).unwrap();
            f
        };
        let (b, o, t) = (p("b", b), p("o", o), p("t", t));
        let rc = merge(ctx, &b, &o, &t, path);
        let log = std::fs::read_to_string(ctx.sync_dir.join("sync.log")).unwrap_or_default();
        (rc, std::fs::read_to_string(&o).unwrap(), log)
    }

    #[test]
    fn the_higher_close_stays_whole_whichever_side_holds_it_ar_4091() {
        let (_d, ctx) = repo();
        let b = "status: \nnote: base\n---\nbody\n";
        let o = "status: failed\nnote: here\n---\nbody\n";
        let t = "status: ok\nnote: there\n---\nbody\n";
        let (rc, out, log) = run(&ctx, b, o, t, "queue/done/2026-11-20/x.md");
        assert_eq!((rc, out.as_str()), (0, t));
        assert!(log.contains("merge-item: queue/done/2026-11-20/x.md closed failed here and ok there; kept the ok close whole"));
    }

    #[test]
    fn a_header_clash_keeps_this_side_and_saves_the_other_under_lost() {
        let (_d, ctx) = repo();
        let b = "open_pr: \nmodel: a\n---\nbody\n";
        let o = "open_pr: x#1\nmodel: a\n---\nbody\n";
        let t = "open_pr: x#2\nmodel: a\n---\nbody\n";
        let (rc, out, log) = run(&ctx, b, o, t, "queue/running/r.md");
        assert_eq!((rc, out.as_str()), (0, o));
        assert!(log.contains("merge-item: queue/running/r.md differs on both sides past what merges, in open_pr: alone"));
        assert_eq!(
            std::fs::read_dir(ctx.sync_dir.join("lost"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn keys_merge_and_the_body_merges_as_text() {
        let (_d, ctx) = repo();
        let b = "model: a\nx: 1\n---\nl1\nl2\nl3\n";
        let o = "model: b\nx: 1\n---\nl1\nl2\nl3\nmine\n";
        let t = "model: a\nx: 2\n---\nfirst\nl1\nl2\nl3\n";
        let (rc, out, _) = run(&ctx, b, o, t, "queue/queued/q.md");
        assert_eq!(
            (rc, out.as_str()),
            (0, "model: b\nx: 2\n---\nfirst\nl1\nl2\nl3\nmine\n")
        );
    }

    #[test]
    fn two_comment_appends_both_stay_in_time_order_and_a_body_edit_does_not_ar_10911() {
        let b = "---\nbody\n## Comments\n10Z a: one\n";
        let o = format!("{b}12Z b: mine\n14Z c: both\n");
        let t = format!("{b}11Z d: theirs\n14Z c: both\n");
        assert_eq!(
            comments(b, &o, &t).as_deref(),
            Some("---\nbody\n## Comments\n10Z a: one\n11Z d: theirs\n12Z b: mine\n14Z c: both\n")
        );
        assert_eq!(comments(b, &o.replace("body", "edit"), &t), None);
        assert_eq!(
            comments("---\nbody\n", "---\nbody\nx\n", "---\nbody\ny\n"),
            None
        );
    }

    #[test]
    fn the_first_comment_on_each_side_opens_one_block_ar_12866() {
        let o = "---\nbody\n\n## Comments\n12Z b: mine\n";
        let t = "---\nbody\n\n## Comments\n11Z d: theirs\n";
        for b in ["---\nbody\n", "---\nbody\n\n"] {
            assert_eq!(
                comments(b, o, t).as_deref(),
                Some("---\nbody\n\n## Comments\n11Z d: theirs\n12Z b: mine\n")
            );
            assert_eq!(comments(b, &o.replace("body", "edit"), t), None);
            assert_eq!(comments(b, &o.replace("## Comments", "## Notes"), t), None);
        }
    }

    #[test]
    fn a_side_with_no_fence_keeps_this_side_whole() {
        let (_d, ctx) = repo();
        let (rc, out, log) = run(&ctx, "a: 1\n", "a: 2\n", "a: 3\n", "queue/queued/q.md");
        assert_eq!((rc, out.as_str()), (0, "a: 2\n"));
        assert!(log.contains("differs on both sides past what merges; kept this side's copy"));
    }
}
