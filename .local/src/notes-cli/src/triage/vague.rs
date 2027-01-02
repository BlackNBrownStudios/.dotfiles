//! The vague class of a skip: a line the human wrote that the sweep cannot read. Route holds it
//! (vague_hold); the sweep posts ONE approval ask for all of them after its passes (vague_post),
//! one numbered entry per line, each recorded `asked`, to `vague`, with the ask's id, which keeps
//! the line out of later sweeps (seen.rs). An answer edits each line in place (vague_answer, from
//! `--answer`) and the next sweep files it, or drops it on `drop`. A sweep that finds the ask still
//! unanswered after INBOX_VAGUE_ASK_DAYS closes it and drops its lines (vague_expire); the watcher
//! wakes at that time (vague_wake), so no sweep polls for it.
//!
//! A line's ask is open until a later `dropped`, `left` or `asked` record of the same words: a drop
//! and an outbox edit write the first themselves, an inbox edit has vague_edit write it, and
//! vague_answer leaves the line with the second.

use super::line::{is_session, post_ask};
use super::model::clean;
use super::{now, run_cmd, Line, Pass};
use std::collections::{BTreeMap, HashSet};
use std::process::Command;

/// The project of a vague ask whose lines are all the outbox's: this runner's own.
const ASK_PROJECT: &str = "agent-runtime";
const DAY_S: i64 = 86_400; // mechanism: seconds in a day

/// One line put to the human: its ask, entry number, source, words, whether the ask is still its
/// own, and when it was asked (epoch).
#[derive(Debug, PartialEq)]
pub(super) struct Asked {
    pub id: String,
    pub index: usize,
    pub from: String,
    pub text: String,
    pub open: bool,
    pub at: i64,
}

/// The first word of an answer as a slug: `Drop.` and `drop, all` both read drop.
pub(super) fn first_word(ans: &str) -> String {
    let w = ans.split_whitespace().next().unwrap_or("").to_lowercase();
    w.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect()
}

/// Words after `drop` that name no new content: `Drop it.` and `drop, all of them` still drop.
const DROP_FILLER: &[&str] = &[
    "it",
    "this",
    "that",
    "these",
    "those",
    "them",
    "all",
    "both",
    "of",
    "the",
    "one",
    "ones",
    "line",
    "lines",
    "everything",
    "please",
];

/// An answer that is the word drop alone, any case or punctuation (`Drop.`, `1: drop;`), or drop
/// with filler only (`drop it`). `drop the X from Y` is new words for the line, not a drop.
fn is_drop(ans: &str) -> bool {
    let mut words = ans
        .split_whitespace()
        .map(first_word)
        .filter(|w| !w.is_empty());
    words.next().as_deref() == Some("drop") && words.all(|w| DROP_FILLER.contains(&w.as_str()))
}

/// What a vague ask's answer does to one of its lines.
#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    Drop,
    Reword(String),
    Repeats,
    NoEntry,
}

/// Each open line's verdict from the answer `ans`, for an ask of `asked` lines: `drop` alone drops
/// every line; otherwise a line's `<n>: ` entry (with one line asked, the whole answer) is its new
/// words, or drop.
pub(super) fn verdicts(ans: &str, asked: usize, open: &[(usize, &str)]) -> Vec<Verdict> {
    let mut rep: BTreeMap<usize, String> = replies(ans).into_iter().collect();
    let whole = rep.is_empty() && is_drop(ans);
    if !whole && asked == 1 {
        rep.entry(1).or_insert_with(|| ans.to_string());
    }
    open.iter()
        .map(|&(index, text)| {
            let words: String = rep
                .get(&index)
                .map(|s| s.chars().filter(|c| !c.is_control()).collect())
                .unwrap_or_default();
            let mut reply = words.split_whitespace().collect::<Vec<_>>().join(" ");
            if reply == "reply" {
                reply.clear(); // the option's own name, picked with no words
            }
            if whole || is_drop(&reply) {
                Verdict::Drop
            } else if reply == text {
                Verdict::Repeats
            } else if reply.is_empty() {
                Verdict::NoEntry
            } else {
                Verdict::Reword(reply)
            }
        })
        .collect()
}

/// The per-line replies in a free-text answer, (n, words) each. An entry is `<n>: <words>` (a
/// colon and a space, so a time like 3:00 is words); entries end at the next one.
pub(super) fn replies(ans: &str) -> Vec<(usize, String)> {
    let b = ans.as_bytes();
    let mut marks: Vec<(usize, usize, usize)> = Vec::new(); // (start, n, body start)
    for i in 0..b.len() {
        if i > 0 && !b[i - 1].is_ascii_whitespace() {
            continue;
        }
        let d = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let ws = b.get(i + d + 1..).map_or(0, |r| {
            r.iter().take_while(|c| c.is_ascii_whitespace()).count()
        });
        if d > 0 && b.get(i + d) == Some(&b':') && ws > 0 {
            if let Ok(n) = ans[i..i + d].parse() {
                marks.push((i, n, i + d + 1 + ws));
            }
        }
    }
    let ends = marks.iter().skip(1).map(|m| m.0).chain([b.len()]);
    marks
        .iter()
        .zip(ends)
        .filter(|((_, _, body), end)| body <= end)
        .map(|(&(_, n, body), end)| {
            (
                n,
                ans[body..end]
                    .trim_end_matches(|c: char| c == ';' || c.is_whitespace())
                    .to_string(),
            )
        })
        .collect()
}

/// The vague lines as numbered entries, `n. [from] text (why)`, each text cut to 100 characters.
fn vague_entries(vague: &[(String, String, String)]) -> String {
    let mut entries = Vec::new();
    for (i, (from, text, why)) in vague.iter().enumerate() {
        let mut t = clean(text, 100);
        if text.chars().count() > 100 {
            t = format!("{}...", t.chars().take(97).collect::<String>());
        }
        let mut e = format!("{}. [{from}] {t}", i + 1);
        if !why.is_empty() {
            e += &format!(" ({})", clean(why, 60));
        }
        entries.push(e);
    }
    entries.join("; ")
}

impl Pass {
    /// Route's skip verdict: a session's follow-up that asks for no work leaves; a vague line of
    /// the human's own waits for the sweep's one ask; any other stays (`leave`). False when a
    /// drop failed.
    pub(super) fn route_skip(
        &mut self,
        line: &Line,
        how: &str,
        class: &str,
        why: &str,
        leave: &mut dyn FnMut(&mut Pass, &str),
    ) -> bool {
        let (from, text) = (line.from.as_str(), line.text.as_str());
        if is_session(text) {
            return self.drop_session(from, &line.raw, text, how);
        }
        if class == "vague" {
            if !self.vague.iter().any(|(f, t, _)| f == from && t == text) {
                self.vague.push((from.into(), text.into(), why.into()));
            }
        } else {
            leave(self, why);
        }
        true
    }

    /// The sweep's one ask for every held line, an approval (only the human knows what a line
    /// meant), posted from no session or pane: the triage runner must not read as blocked on it.
    /// A failed post records nothing, so the next sweep meets the lines again.
    pub(super) fn vague_post(&mut self) -> bool {
        if self.vague.is_empty() {
            return true;
        }
        let ctx = vague_entries(&self.vague);
        let proj = self
            .vague
            .iter()
            .map(|v| v.0.as_str())
            .find(|f| *f != "outbox")
            .unwrap_or(ASK_PROJECT)
            .to_string();
        let q = format!(
            "{} line(s) of yours are too vague to act on: what did each mean, or drop it?",
            self.vague.len()
        );
        if self.dry {
            println!("would ask [vague] {q}: {ctx}");
            self.asked += 1;
            return true;
        }
        let ctx = format!(
            "inbox-triage could not tell what these lines ask. Lines: {ctx}. Answer drop to drop all of them, or one entry per line, like '1: what I meant; 2: drop'. An unanswered ask drops them after {} days.",
            self.vague_days
        );
        let opts =
            "drop=drop every line listed|reply=answer one entry per line: its new words, or drop";
        let why = "a line nobody can read is cheaper dropped than guessed at";
        let o = post_ask(&proj, opts, "drop", why, &ctx, &q);
        let id = o.out.lines().last().unwrap_or("").to_string();
        if !o.ok() || id.is_empty() {
            self.say(&format!(
                "vague: the ask did not post: {}",
                o.err.lines().last().unwrap_or("")
            ));
            return false;
        }
        for (from, text, _) in std::mem::take(&mut self.vague) {
            let a = [
                "ingest", "record", "--action", "asked", "--from", &from, "--to", "vague", "--why",
                &id, "--", &text,
            ];
            if !self.notes(&a).ok() {
                self.say(&format!("{from}: not recorded as asked: {text}"));
            }
        }
        self.asked += 1;
        true
    }

    /// The lines put to the human, one per vague `asked` record (of ask `id`, or of every ask).
    pub(super) fn vague_records(&self, id: Option<&str>) -> Vec<Asked> {
        let ev = self.events();
        let r: Vec<_> = ev
            .iter()
            .filter(|e| {
                matches!(e.action.as_str(), "dropped" | "left")
                    || (e.action == "asked" && e.to == "vague")
            })
            .collect();
        let mut by_ask: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for e in r.iter().filter(|e| e.action == "asked") {
            let w = e.why.as_deref().unwrap_or("");
            if id.is_none_or(|i| i == w) {
                by_ask.entry(w).or_default().push(*e);
            }
        }
        let mut out = Vec::new();
        for (w, asked) in by_ask {
            for (i, v) in asked.into_iter().enumerate() {
                let last = r.iter().rfind(|e| e.from == v.from && e.text == v.text);
                let open = last.is_some_and(|l| l.action == "asked" && l.why.as_deref() == Some(w));
                let at = crate::moment::instant(&v.ts).map_or(0, |t| t.as_second());
                out.push(Asked {
                    id: w.into(),
                    index: i + 1,
                    from: v.from.clone(),
                    text: v.text.clone(),
                    open,
                    at,
                });
            }
        }
        out
    }

    /// The line's words become what the human meant, in place; the next sweep routes it anew.
    fn vague_edit(&mut self, from: &str, raw: &str, text: &str, reply: &str) -> bool {
        if self.dry {
            println!("would edit [{from}] {text} -> {reply}");
            return true;
        }
        let to = format!("--to={reply}");
        let ok = if from == "outbox" {
            self.notes(&["outbox", "edit", "--exact", &to, "--", raw])
                .ok()
        } else {
            // an outbox edit records the old words as dropped itself; a sheet's inbox edit does not
            let ok = self
                .notes(&["ptask", from, "--exact", "inbox", "edit", &to, "--", raw])
                .ok();
            if ok {
                self.note(
                    "dropped",
                    from,
                    "edited by the vague ask's answer",
                    text,
                    "",
                );
            }
            ok
        };
        if !ok {
            self.say(&format!("{from}: not edited, left: {text}"));
            self.note(
                "refused",
                from,
                "the vague ask's answer could not be applied",
                text,
                "",
            );
            self.failed += 1;
        }
        ok
    }

    /// The whole line holding these words, an open one before a ticked or started one. None when
    /// there is none (removed or reworded by hand, its project gone), recorded `dropped` so no later
    /// sweep retries it; any other unreadable list is a failure, nothing recorded.
    fn vague_find(&mut self, id: &str, from: &str, text: &str) -> Option<String> {
        let list: Vec<&str> = if from == "outbox" {
            vec!["outbox", "list", "--json"]
        } else {
            vec!["ptask", from, "inbox", "--json"]
        };
        let o = self.notes(&list);
        let lines: Vec<serde_json::Value> = match (o.ok(), serde_json::from_str(&o.out)) {
            (true, Ok(v)) => v,
            // `notes` exits 1 for a missing project as for a broken read: only its message tells them apart.
            _ if o
                .err
                .contains(&format!("no current project named '{from}'")) =>
            {
                Vec::new()
            }
            _ => {
                self.say(&format!(
                    "{from}: cannot read its lines, so ask {id}'s line waits: {text}"
                ));
                self.why(&format!("{from}: cannot read its lines"));
                self.failed += 1;
                return None;
            }
        };
        let raws: Vec<&str> = lines
            .iter()
            .filter(|l| l["text"] == text)
            .filter_map(|l| l["raw"].as_str())
            .collect();
        let ticked = |r: &&&str| ["- [x]", "- [X]", "- [/]"].iter().any(|p| r.starts_with(p));
        if let Some(r) = raws.iter().find(|r| !ticked(r)).or(raws.first()) {
            return Some(r.to_string());
        }
        self.say(&format!(
            "{from}: ask {id}'s line is no longer there: {text}"
        ));
        self.note(
            "dropped",
            from,
            &format!("vague (ask {id}): the line was already gone"),
            text,
            "",
        );
        None
    }

    /// The ask closes; a close that fails is said and counted.
    fn vague_close(&mut self, id: &str, why: &str) -> bool {
        if self.dry {
            println!("would close ask {id} ({why})");
            return true;
        }
        let o = run_cmd(Command::new("agent-ask").args(["drop", id, why]), None);
        if !o.ok() {
            self.say(&format!(
                "ask {id}: not closed: {}",
                o.err.lines().last().unwrap_or("")
            ));
            self.why(&format!("ask {id} did not close"));
            self.failed += 1;
        }
        o.ok()
    }

    /// A pending ask with no open line left asks nothing, so it is closed: one list of the open
    /// asks, never a show per ask ever posted.
    fn vague_settled(&mut self) {
        let recs = self.vague_records(None);
        let open: HashSet<&str> = recs
            .iter()
            .filter(|r| r.open)
            .map(|r| r.id.as_str())
            .collect();
        let settled: HashSet<String> = recs
            .iter()
            .filter(|r| !open.contains(r.id.as_str()))
            .map(|r| r.id.clone())
            .collect();
        if settled.is_empty() {
            return;
        }
        let o = run_cmd(
            Command::new("agent-ask").args(["list", "--all", "--open"]),
            None,
        );
        if !o.ok() {
            self.fail("cannot list the pending asks");
            self.failed += 1;
            return;
        }
        let pending: Vec<String> = o
            .out
            .lines()
            .filter_map(|l| l.split('\t').next())
            .filter(|id| settled.contains(*id))
            .map(String::from)
            .collect();
        for id in pending {
            self.vague_close(&id, "vague: its lines are settled");
        }
    }

    /// The human's answer to a vague ask (ask-resume runs it through `--answer`, no model): `drop`
    /// alone drops every line, otherwise each line's entry says its new words or `drop`. A line the
    /// answer names no entry for, or repeats the words of, is left with why. 1 when a line could
    /// not be settled; the next sweep's vague_expire tries it again.
    pub(super) fn vague_answer(&mut self, id: &str) -> i32 {
        let o = run_cmd(Command::new("agent-ask").args(["show", id]), None);
        if !o.ok() {
            self.say(&format!("ask {id}: cannot read it"));
            return 1;
        }
        let ans = agent_core::line_value(&o.out, "answer").to_string();
        if ans.is_empty() {
            self.say(&format!("ask {id}: no answer yet"));
            return 1;
        }
        let before = self.failed;
        let recs = self.vague_records(Some(id));
        let open: Vec<&Asked> = recs.iter().filter(|r| r.open).collect();
        let lines: Vec<(usize, &str)> = open.iter().map(|r| (r.index, r.text.as_str())).collect();
        for (r, v) in open.iter().zip(verdicts(&ans, recs.len(), &lines)) {
            let Some(raw) = self.vague_find(id, &r.from, &r.text) else {
                continue;
            };
            match v {
                Verdict::Drop => {
                    self.drop_session(
                        &r.from,
                        &raw,
                        &r.text,
                        &format!("vague (ask {id} answered drop)"),
                    );
                }
                Verdict::Repeats => self.left(
                    &r.from,
                    &r.text,
                    &format!("ask {id}'s answer repeats the line"),
                ),
                Verdict::Reword(reply) => {
                    if self.vague_edit(&r.from, &raw, &r.text, &reply) {
                        self.answered += 1;
                    }
                }
                Verdict::NoEntry => self.left(
                    &r.from,
                    &r.text,
                    &format!("ask {id} named no entry {} for this line", r.index),
                ),
            }
        }
        i32::from(self.failed != before)
    }

    /// Before a sweep's passes, each open vague ask is settled: an answered one whose resume did not
    /// finish is finished; a pending one past INBOX_VAGUE_ASK_DAYS is closed and its lines dropped;
    /// a cancelled one leaves its lines, unless this expiry closed it (its drop is tried again). An
    /// ask that would not close keeps its lines. False on any failure, so the watcher retries.
    pub(super) fn vague_expire(&mut self) -> bool {
        let before = self.failed;
        let t = now();
        self.vague_swept = t;
        let days = self.vague_days;
        let mut done: HashSet<String> = HashSet::new();
        for r in self.vague_records(None) {
            if !r.open || !done.insert(r.id.clone()) {
                continue;
            }
            let show = run_cmd(Command::new("agent-ask").args(["show", &r.id]), None).out;
            let mut status = agent_core::line_value(&show, "status").to_string();
            if status == "cancelled"
                && agent_core::line_value(&show, "closed_reason")
                    .to_string()
                    .starts_with("vague: unanswered")
            {
                status = "expired".into();
            }
            let id = r.id.clone();
            match status.as_str() {
                "answered" => {
                    self.vague_answer(&id);
                }
                "pending" | "expired" => {
                    if status == "pending"
                        && (t - r.at < days * DAY_S
                            || !self.vague_close(
                                &id,
                                &format!("vague: unanswered {days}d, its lines dropped"),
                            ))
                    {
                        continue;
                    }
                    for l in self.vague_records(Some(&id)).into_iter().filter(|l| l.open) {
                        if let Some(raw) = self.vague_find(&id, &l.from, &l.text) {
                            self.drop_session(
                                &l.from,
                                &raw,
                                &l.text,
                                &format!("vague (ask {id} unanswered {days}d)"),
                            );
                        }
                    }
                }
                "" => self.say(&format!("ask {id}: cannot read it; its vague lines wait")),
                _ => {
                    for l in self.vague_records(Some(&id)).into_iter().filter(|l| l.open) {
                        self.left(
                            &l.from,
                            &l.text,
                            &format!("its vague ask {id} ended {status} with no answer"),
                        );
                    }
                }
            }
        }
        self.vague_settled();
        self.failed == before
    }

    /// The epoch the earliest open vague ask runs out, the one moment no save announces. An ask
    /// already past its days when vague_expire looked could not be settled: the next save tries it.
    pub(super) fn vague_wake(&self) -> Option<i64> {
        let span = self.vague_days * DAY_S;
        let recs = self.vague_records(None);
        recs.iter()
            .filter(|r| r.open && r.at + span > self.vague_swept)
            .map(|r| r.at + span)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_split_at_each_numbered_entry_and_keep_a_time_as_words() {
        let r = replies("1: the menu one, at 3:00; 2: drop");
        assert_eq!(
            r,
            vec![(1, "the menu one, at 3:00".into()), (2, "drop".into())]
        );
        assert!(replies("drop").is_empty());
        assert_eq!(first_word("Drop, all of them"), "drop");
    }

    #[test]
    fn only_drop_alone_drops_and_drop_the_x_from_y_rewords() {
        let one = [(1, "fix the thing")];
        for ans in [
            "drop",
            "Drop.",
            "1: drop",
            "1: drop;",
            "Drop it.",
            "drop, all of them",
        ] {
            assert_eq!(verdicts(ans, 1, &one), [Verdict::Drop], "{ans}");
        }
        let words = "drop the timer from the menu";
        for ans in [words.to_string(), format!("1: {words}")] {
            assert_eq!(
                verdicts(&ans, 1, &one),
                [Verdict::Reword(words.into())],
                "{ans}"
            );
        }
        let two = [(1, "fix the thing"), (2, "the other one")];
        for ans in ["drop", "Drop all of them"] {
            assert_eq!(
                verdicts(ans, 2, &two),
                [Verdict::Drop, Verdict::Drop],
                "{ans}"
            );
        }
        assert_eq!(
            verdicts(&format!("1: drop; 2: {words}"), 2, &two),
            [Verdict::Drop, Verdict::Reword(words.into())]
        );
        assert_eq!(
            verdicts(&format!("1: {words}; 2: drop"), 2, &two),
            [Verdict::Reword(words.into()), Verdict::Drop]
        );
        // several lines and no numbered entry: words that start with drop name no line
        assert_eq!(
            verdicts(words, 2, &two),
            [Verdict::NoEntry, Verdict::NoEntry]
        );
        assert_eq!(
            verdicts("1: fix the thing; 2: reply", 2, &two),
            [Verdict::Repeats, Verdict::NoEntry]
        );
    }

    #[test]
    fn records_number_each_asks_lines_and_close_one_a_later_record_took_over() {
        let dir = std::env::temp_dir().join(format!("triage-vague-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rec = dir.join("ingest.jsonl");
        let ev = |a: &str, to: &str, why: &str, text: &str, ts: &str| {
            format!(
                r#"{{"ts":"{ts}","action":"{a}","from":"outbox","to":"{to}","text":"{text}","why":"{why}"}}"#
            )
        };
        let lines = [
            ev("asked", "vague", "a-1", "x", "2026-12-01T00:00:00Z"),
            ev("asked", "vague", "a-1", "y", "2026-12-01T00:00:00Z"),
            ev("dropped", "", "gone", "y", "2026-12-02T00:00:00Z"),
        ];
        std::fs::write(&rec, lines.join("\n")).unwrap();
        let p = Pass {
            record: rec,
            vague_days: 3,
            ..Default::default()
        };
        let r = p.vague_records(None);
        assert_eq!(
            (r[0].index, r[0].open, r[1].index, r[1].open),
            (1, true, 2, false)
        );
        assert_eq!(p.vague_wake(), Some(r[0].at + 3 * DAY_S));
        // Past its span the ask sets no wake, so the watcher does not rerun every second.
        let late = Pass {
            vague_swept: r[0].at + 4 * DAY_S,
            ..p
        };
        assert_eq!(late.vague_wake(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn held(from: &str, text: &str, why: &str) -> (String, String, String) {
        (from.into(), text.into(), why.into())
    }

    #[test]
    fn the_ask_numbers_each_line_and_cuts_a_long_one() {
        let long = |n| "x".repeat(n);
        let got = vague_entries(&[held("p", "a", "no verb"), held("outbox", &long(100), "")]);
        let want = format!("1. [p] a (no verb); 2. [outbox] {}", long(100));
        assert_eq!(got, want);
        let got = vague_entries(&[held("p", &long(101), &long(70))]);
        let want = format!("1. [p] {}... ({})", long(97), long(60));
        assert_eq!(got, want);
    }

    #[test]
    fn a_skipped_line_is_dropped_held_or_left_by_who_wrote_it_and_why() {
        let mut p = Pass {
            dry: true,
            ..Default::default()
        };
        let mut left = Vec::new();
        let mut skip = |p: &mut Pass, text: &str, class: &str| {
            let l = Line {
                from: "p".into(),
                text: text.into(),
                ..Default::default()
            };
            let mut leave = |_: &mut Pass, why: &str| left.push(why.to_string());
            assert!(p.route_skip(&l, "how", class, "why", &mut leave));
            (p.dropped, p.vague.len())
        };
        assert_eq!(skip(&mut p, "#from/s1 done", "vague"), (1, 0));
        assert_eq!(skip(&mut p, "the thing", "vague"), (1, 1));
        assert_eq!(skip(&mut p, "the thing", "vague"), (1, 1)); // asked about once
        assert_eq!(skip(&mut p, "the other", "vague"), (1, 2));
        assert_eq!(skip(&mut p, "a note", ""), (1, 2));
        assert_eq!(left, ["why"]);
        assert!(p.vague_post());
        assert_eq!(p.asked, 1); // one ask for both
    }

    #[test]
    fn a_sweep_with_no_vague_line_asks_nothing() {
        let mut p = Pass::default();
        assert!(p.vague_post());
        assert_eq!(p.asked, 0);
    }

    #[test]
    fn an_asks_lines_are_its_own_and_go_to_the_ask_that_took_them_over() {
        let dir = std::env::temp_dir().join(format!("triage-vague-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ev = |to: &str, why: &str, text: &str| {
            let e = serde_json::json!({"ts": "2026-12-01T00:00:00Z", "action": "asked", "from": "p", "to": to, "text": text, "why": why});
            format!("{e}\n")
        };
        let events = [
            ev("vague", "a-1", "x"),
            ev("", "a-3", "which project"),
            ev("vague", "a-2", "x"),
        ];
        let p = Pass {
            record: dir.join("ingest.jsonl"),
            ..Default::default()
        };
        std::fs::write(&p.record, events.concat()).unwrap();
        let of = |id| {
            let r = p.vague_records(id).into_iter();
            r.map(|a| (a.id, a.index, a.open)).collect::<Vec<_>>()
        };
        let (old, new) = (("a-1".to_string(), 1, false), ("a-2".to_string(), 1, true));
        assert_eq!(of(None), [old, new.clone()]);
        assert_eq!(of(Some("a-2")), [new]);
        assert!(of(Some("a-3")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
