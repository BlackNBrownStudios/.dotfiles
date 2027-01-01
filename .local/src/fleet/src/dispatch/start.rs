//! The start's depth 0: the lines a start's brief reads off its item, and the `routed:` it records.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! start-routed HARNESS                   the `routed:` a start on HARNESS records (startfresh.rs)

use super::key_text;
use super::op::{item, text_out, Ops};
use super::verbs::hold_free;
use fleet_base::clock;
use fleet_base::json::{self, Value};

/// The comments left on the item since its last run started, oldest first and the last five at
/// most, under their header, or none. The cutoff is `started` (a re-attach of the live run) else
/// `first_started` (a requeued item: the queue drops `started` then), so a run is not read its own
/// earlier words again; an item that never ran gets them all. A requeued item keeps its FIRST start
/// (the queue stores no later one), so a twice-requeued item may replay a comment it already acted
/// on: a repeat costs less than a lost direction, so the cutoff is inclusive too. agent-queue
/// comment writes them, `show --json` and `list --json` return them as `comments` (agent-queue
/// docs/contract.md "Comments"). A comment is a copy of what stood when it was written, so one that
/// names a hold released since says so on its line (ended_holds).
pub fn comments(it: &Value) -> Vec<String> {
    comments_with(it, &|text, at| {
        ended_holds(text, at, &audit_log(), &hold_free)
    })
}

/// comments, with `ended(text, at)` the ended holds a comment written at `at` names.
fn comments_with(it: &Value, ended: &dyn Fn(&str, &str) -> Vec<String>) -> Vec<String> {
    let head19 = |s: &str| s.chars().take(19).collect::<String>();
    let none = Value::Str(String::new());
    let since = match it.or("started", it.or("first_started", &none)) {
        Value::Str(s) => head19(s),
        _ => return vec![],
    };
    let all: Vec<&Value> = match it.at("comments") {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        v if !v.truthy() => vec![],
        _ => return vec![],
    };
    let mut kept = vec![];
    for c in all {
        // jq stops on a comment or an `at` it cannot slice, and then says nothing at all
        if !matches!(c, Value::Obj(_) | Value::Null) {
            return vec![];
        }
        match c.at("at") {
            Value::Str(at) if head19(at) >= since => kept.push(c),
            Value::Str(_) | Value::Null => {}
            _ => return vec![],
        }
    }
    if kept.is_empty() {
        return vec![];
    }
    let mut out = vec!["Comments left on this item since its run began, oldest first (one you already acted on may repeat; the newest wins); a human comment is a direction to follow:".to_string()];
    out.extend(kept[kept.len().saturating_sub(5)..].iter().map(|c| {
        let text = c.at("text").text();
        let notes: String = ended(&text, &c.at("at").text())
            .iter()
            .map(|h| format!(" (hold {h} has ended: its pause no longer applies)"))
            .collect();
        format!(
            "  {} {}: {text}{notes}",
            c.at("at").text(),
            c.at("by").text(),
        )
    }));
    out
}

/// The audit log, which names every hold ever placed; one that cannot be read names none, so a
/// comment prints as it was written.
fn audit_log() -> String {
    std::fs::read_to_string(agent_core::audit::path()).unwrap_or_default()
}

/// The holds `text` names as `hold <name>`, `hold:<name>` or `hold/<name>`, each once, that stood when
/// it was written (`at`) and that `free` says are not held now. The audit log decides both what is a
/// hold's name and when it stood, so "hold the PR" names none, and a "hold promote" written while that
/// hold was free stays the instruction it is. The log is parsed only for a text that could name one.
fn ended_holds(text: &str, at: &str, audit: &str, free: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut named: Vec<&str> = vec![];
    for (i, _) in text.match_indices("hold") {
        let inside = text[..i].chars().next_back().is_some_and(name_char);
        let Some(rest) = text[i + 4..].strip_prefix([' ', ':', '/']) else {
            continue;
        };
        let rest = rest.trim_start_matches('`');
        let name = &rest[..rest.find(|c: char| !name_char(c)).unwrap_or(rest.len())];
        let name = name.trim_end_matches('.');
        if !inside && !name.is_empty() && !named.contains(&name) {
            named.push(name);
        }
    }
    let Some(at) = clock::iso_epoch(at).filter(|_| !named.is_empty()) else {
        return vec![];
    };
    let lines: Vec<Value> = audit
        .lines()
        .filter(|l| l.contains("\"hold."))
        .filter_map(json::parse)
        .filter(|v| v.at("outcome").as_str() == Some("ok"))
        .collect();
    named.retain(|n| stood(&lines, n, at) && free(n));
    named.into_iter().map(String::from).collect()
}

/// Whether hold `name` stood at `at`: its last line by then placed it (`hold.set` from the hub or web).
fn stood(lines: &[Value], name: &str, at: i64) -> bool {
    let mut on = false;
    for v in lines {
        if v.at("target").as_str() != Some(name)
            || v.at("at").as_f64().is_none_or(|t| t as i64 > at)
        {
            continue;
        }
        match v.at("action").as_str() {
            Some("hold.placed" | "hold.set") => on = true,
            Some("hold.released") => on = false,
            _ => {}
        }
    }
    on
}

/// A character of a hold's name (`runners.<host>` has dots).
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
}

/// An earlier run of the item handed it to this fresh session to keep its context small
/// (agent-queue handoff, `handoff:` its note): the new session reads that note before anything else.
/// An item handed off with --await (agent-land left the PR to its checks or its merge queue, ar-6496)
/// has `awaiting:` its PR: the session that starts on that PR next is a lander or a
/// fix-ci session, and the note holds the landing command to re-run.
pub fn handoff_line(it: &Value) -> Option<String> {
    let note = key_text(it, "handoff");
    if note.is_empty() {
        return None;
    }
    let aw = key_text(it, "awaiting");
    Some(if aw.is_empty() {
        format!("An earlier run of this item handed it to this fresh session to keep context small (agent-queue handoff): read {note} first. It says what is done, what is next and what that run learned; do not redo what it finished, and keep that file as this run's plan.")
    } else {
        format!("An earlier run of this item left {aw} to its checks or its merge queue and ended (agent-queue handoff --await): read {note} first. It holds the landing command that run was on; re-run it (agent-land merges a green PR and records it on the item), or fix the PR first when it is red.")
    })
}

/// An earlier run of the item pushed its unfinished work (`salvage:` <branch>@<sha>, from
/// agent-codex or, for a run lost with its host, settle_item) and this start does not resume that
/// run: the new session starts from that work.
pub(crate) fn salvage_line(it: &Value) -> Option<String> {
    let sv = key_text(it, "salvage");
    if sv.is_empty() {
        return None;
    }
    let (branch, sha) = match sv.rfind('@') {
        Some(i) => (&sv[..i], &sv[i + 1..]),
        None => (sv.as_str(), sv.as_str()),
    };
    Some(format!("An earlier run of this item left its unfinished work on branch {branch} at {sha} on origin: start from it, not from the trunk (git fetch origin {branch} && git reset --keep {sha}, on this worktree's branch). If a PR is already open from {branch}, push to that branch instead of opening a second one."))
}

/// An earlier run of the item was lost with its host or to its memory (settle_item, `lost:` <host>
/// ...): the new session hears where it ran and the status note that run left (after `; was: ` in
/// `note`), the only account of how far it got past its last push. Its work is on salvage_line's
/// branch or brief.rs pr_line's PR, or nowhere.
pub(crate) fn lost_line(it: &Value) -> Option<String> {
    let lost = key_text(it, "lost");
    if lost.is_empty() {
        return None;
    }
    let host = lost.split(' ').next().unwrap_or("");
    let note = key_text(it, "note");
    let said = match note.split_once("; was: ") {
        Some((_, n)) if !n.is_empty() => format!(" Its last note: {n}"),
        _ => String::new(),
    };
    Some(format!("An earlier run of this item on {host} was lost when that machine stopped answering, rebooted or ran out of memory: anything it had not pushed is gone with it.{said}"))
}

/// The `routed:` a start of the item on `harness` records: none on claude, so an earlier route's
/// record cannot make a later hand pin of that harness read as no pin; else the item's own, which
/// start_item sets for a routed start. A harness the item's worker named is no hand pin either, so the
/// next start reads the worker again.
pub fn routed(it: &Value, harness: &str) -> String {
    if harness == "claude" {
        String::new()
    } else if super::stage_worker::harness(it) == harness {
        harness.to_string()
    } else {
        key_text(it, "routed")
    }
}

pub(crate) const OPS: &Ops = &[("start-routed", &[], 1, |c| {
    let h = c.word(0, "a harness")?;
    Ok(text_out(&routed(&item(c)?, h)))
})];

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn comments_since_the_run_began_are_the_last_five_under_their_header() {
        let it = v(r#"{"started":"2026-12-01T10:00:00Z","comments":[
            {"at":"2026-12-01T09:00:00Z","by":"h","text":"old"},
            {"at":"2026-12-01T10:00:00+00:00","by":"h","text":"c1"},
            {"at":"2026-12-01T11:00:00Z","by":"h","text":"c2"},
            {"at":"2026-12-01T12:00:00Z","by":"a","text":"c3"},
            {"at":"2026-12-01T13:00:00Z","by":"a","text":"c4"},
            {"at":"2026-12-01T14:00:00Z","by":"a","text":"c5"},
            {"at":"2026-12-01T15:00:00Z","by":"h","text":"c6"}]}"#);
        let out = comments(&it);
        assert_eq!(out.len(), 6);
        assert!(out[0].starts_with("Comments left on this item since its run began"));
        assert_eq!(out[1], "  2026-12-01T11:00:00Z h: c2");
        assert_eq!(out[5], "  2026-12-01T15:00:00Z h: c6");
        // an item that never ran gets them all; first_started is the cutoff of a requeued one
        assert_eq!(
            comments(&v(r#"{"comments":[{"at":"x","by":"h","text":"t"}]}"#)).len(),
            2
        );
        let rq = v(
            r#"{"first_started":"2026-12-02","comments":[{"at":"2026-12-01","by":"h","text":"t"}]}"#,
        );
        // NEGATIVE CONTROL: comments before the cutoff, or none, print nothing
        assert!(comments(&rq).is_empty());
        assert!(comments(&v(r#"{"started":"2026"}"#)).is_empty());
        assert!(comments(&Value::Null).is_empty());
    }

    // 100 is 1970-01-01T00:01:40Z
    const LOG: &str = r#"{"at":100,"action":"hold.placed","target":"ar-8003-rewrites","outcome":"ok"}
{"at":100,"action":"hold.placed","target":"cpu","outcome":"ok"}
{"at":100,"action":"hold.placed","target":"unity","outcome":"failed: held by human"}
{"at":100,"action":"hold.placed","target":"runners","outcome":"ok"}
{"at":100,"action":"hold.placed","target":"runners.box","outcome":"ok"}
{"at":100,"action":"hold.placed","target":"runners.old","outcome":"ok"}
{"at":100,"action":"hold.set","target":"intake","outcome":"ok"}
{"at":200,"action":"hold.released","target":"ar-8003-rewrites","outcome":"ok"}"#;
    const DURING: &str = "1970-01-01T00:02:00Z";

    /// Every hold but `cpu` and `runners.box` is free.
    fn ended(text: &str, at: &str) -> Vec<String> {
        ended_holds(text, at, LOG, &|h| !["cpu", "runners.box"].contains(&h))
    }

    #[test]
    fn a_comment_that_names_a_released_hold_says_the_pause_is_over() {
        // the comment that stopped nine restarted ports on 2026-12-29
        let it = v(
            r#"{"comments":[{"at":"1970-01-01T00:02:00Z","by":"h","text":"The human paused the rewrites (ask jNNGA6 answered pause, hold ar-8003-rewrites). Stop there. Your item is tagged hold:ar-8003-rewrites."}]}"#,
        );
        let out = comments_with(&it, &ended);
        assert!(
            out[1].ends_with("Your item is tagged hold:ar-8003-rewrites. (hold ar-8003-rewrites has ended: its pause no longer applies)"),
            "{out:?}"
        );
        for (text, hold) in [
            ("see #hold/ar-8003-rewrites", "ar-8003-rewrites"),
            ("hold `ar-8003-rewrites` is on", "ar-8003-rewrites"),
            ("wait for hold runners.old.", "runners.old"),
            ("hold intake, stop there", "intake"), // set from the web
        ] {
            assert_eq!(ended(text, DURING), [hold], "{text}");
        }
    }

    #[test]
    fn a_comment_that_names_no_ended_hold_prints_as_written() {
        // NEGATIVE CONTROLS: a hold still in force (one dotted, its free prefix a hold too), one never
        // placed, no hold's name, a longer name, a word that ends in hold, a name with no `hold` before it
        for text in [
            "hold cpu. Wait",
            "hold runners.box is on",
            "hold unity",
            "hold the PR until Friday",
            "hold ar-8003-rewrites-2",
            "threshold ar-8003-rewrites",
            "ar-8003-rewrites",
            "hold",
        ] {
            assert!(ended(text, DURING).is_empty(), "{text}");
            let it = v(&format!(
                r#"{{"comments":[{{"at":"{DURING}","by":"h","text":"{text}"}}]}}"#
            ));
            assert_eq!(
                comments_with(&it, &ended)[1],
                format!("  {DURING} h: {text}")
            );
        }
        // written while the hold was free, before it or after it, the words are their own instruction
        for at in ["1970-01-01T00:01:00Z", "1970-01-01T00:05:00Z", "x"] {
            assert!(
                ended("hold ar-8003-rewrites until I look", at).is_empty(),
                "{at}"
            );
        }
        // a log that cannot be read names no hold
        assert!(ended_holds("hold ar-8003-rewrites", DURING, "", &|_| true).is_empty());
    }

    #[test]
    fn handoff_line_names_the_note_and_the_awaited_pr() {
        let plain = handoff_line(&v(r#"{"handoff":"/p/n.md"}"#)).unwrap();
        assert!(plain.contains("(agent-queue handoff): read /p/n.md first."));
        let aw = handoff_line(&v(r#"{"handoff":"/p/n.md","awaiting":"o/r#5"}"#)).unwrap();
        assert!(aw.starts_with("An earlier run of this item left o/r#5 to its checks"));
        // NEGATIVE CONTROL: no handoff, no line, whatever else it awaits
        assert_eq!(
            handoff_line(&v(r#"{"awaiting":"o/r#5","handoff":""}"#)),
            None
        );
    }

    #[test]
    fn salvage_line_splits_branch_and_sha_at_the_last_at() {
        let l = salvage_line(&v(r#"{"salvage":"agent/a@b@abc123"}"#)).unwrap();
        assert!(l.contains("on branch agent/a@b at abc123 on origin"));
        assert!(l.contains("git fetch origin agent/a@b && git reset --keep abc123"));
        // NEGATIVE CONTROL: none, no line
        assert_eq!(salvage_line(&v(r#"{"salvage":null}"#)), None);
    }

    #[test]
    fn lost_line_names_the_host_and_the_note_after_was() {
        let l = lost_line(&v(
            r#"{"lost":"razer 2026-12-01","note":"lost; was: pushed phase 1; was: x"}"#,
        ))
        .unwrap();
        assert!(l.starts_with("An earlier run of this item on razer was lost"));
        assert!(l.ends_with("gone with it. Its last note: pushed phase 1; was: x"));
        let bare = lost_line(&v(r#"{"lost":"asus","note":"no marker"}"#)).unwrap();
        assert!(bare.ends_with("gone with it."));
        // NEGATIVE CONTROL: no lost, no line
        assert_eq!(lost_line(&v(r#"{"note":"a; was: b"}"#)), None);
    }

    #[test]
    fn routed_is_none_on_claude_and_the_item_s_own_elsewhere() {
        let it = v(r#"{"routed":"qwen"}"#);
        assert_eq!(routed(&it, "qwen"), "qwen");
        assert_eq!(routed(&v("{}"), "qwen"), "");
        // the worker's harness is recorded as a route's, never as a pin
        let laid = v(r#"{"agent":"codex","worker_harness":"codex"}"#);
        assert_eq!(routed(&laid, "codex"), "codex");
        // NEGATIVE CONTROL: claude records none, whatever the item says
        assert_eq!(routed(&it, "claude"), "");
    }
}
