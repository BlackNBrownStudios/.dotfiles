//! What a later sweep skips, and the lines that name work already on a board or in agent-queue.
//!
//! The seen map: a line the model left before the binary or route.md last changed is asked once
//! more, so a better router reaches what an older one passed over, and so is a refused one.
//! A line a paused board refused (`paused: <board>:`) waits while that board is paused; an unfiled
//! line left while its project's dispatch is off (`unfiled: <project>:`) waits while the switch
//! reads off; one the board refused in other words waits out the day; one left for the planner
//! (`plan: `) is the planner's until a `planned` record; one put to the human in a vague ask waits
//! until it is dropped or left.
//!
//! A line that ends in `(row <id>)` is a row a session returned to the Inbox for the human: it is
//! left with the reopen that takes it back; one that only mentions a row in its words goes on like
//! any other. `(was <id>)` is a row `notes ptask unfile` sent back for the planner: never
//! typed-and-filed, it goes to the model, and one of a project whose dispatch is off is left
//! instead. A `check(validate): ...` line whose validate item is already live or done in
//! agent-queue (decided from its `review_pr`, never the model) is dropped, and so is an epic's
//! verify line from a session or runner: its agent-queue item is the verify's only record.

use super::{Line, Out, Pass};
use crate::ingest::Event;
use agent_core::day;
use fleet_base::ere::Ere;
use std::collections::{HashMap, HashSet};

/// `(row <id>)` or `(row <id>, <words>)` at the end of a line, before its tags and marker only.
const ROW_REF: &str = "[(]row ([a-z][a-z0-9]*-[0-9]+)(,[^)]*)?[)]([[:space:]]+#[^[:space:]]+)*[[:space:]]*(<!--.*-->)?[[:space:]]*$";
const WAS: &str = "[(]was ([a-z][a-z0-9]*-[0-9]+)[,)]";
const VALIDATE_LINE: &str = "^check\\(validate\\):([[:space:]]|$)";
const SLUG_CHARS: &str = "abcdefghijklmnopqrstuvwxyz0123456789._-";

/// The record's seen map and, for an outbox line asked again, the projects its neighbours went to.
#[derive(Default)]
pub(super) struct Seen {
    pub seen: HashSet<String>,
    pub near: HashMap<String, Vec<String>>,
}

impl Seen {
    pub fn has(&self, from: &str, text: &str) -> bool {
        self.seen.contains(&format!("{from}\t{text}"))
    }
}

impl Pass {
    /// The projects paused for intake, those whose dispatch switch is off and those whose inbox
    /// is off, from one read of `notes projects --switches`. A failed read stops the pass: an
    /// empty held list would file every unfiled line again, an empty off list read every inbox.
    pub(super) fn read_switches(&mut self) -> bool {
        let o = self.notes(&["projects", "--switches"]);
        if !o.ok() {
            self.fail(&format!("notes projects --switches failed: {}", o.last()));
            return false;
        }
        (self.paused, self.held, self.off) = Default::default();
        for l in o.out.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            match f.as_slice() {
                [p, "intake", "paused", ..] if !self.paused.iter().any(|x| x == p) => {
                    self.paused.push(p.to_string())
                }
                [p, "dispatch", "off", ..] => {
                    self.held.insert(p.to_string(), "off".into());
                }
                [p, "inbox", "off", ..] => {
                    self.off.insert(p.to_string());
                }
                _ => {}
            }
        }
        true
    }

    /// The chain event log's events, none when it is missing. A line that does not parse is
    /// skipped, so one torn write never makes every line read as new.
    pub(super) fn events(&self) -> Vec<Event> {
        std::fs::read_to_string(&self.record)
            .map(|t| parse_events(&t))
            .unwrap_or_default()
    }

    /// The chain event log read for the seen map; `since` is the newest change of the binary or route.md.
    pub(super) fn record_seen(&self, since: i64) -> Seen {
        let mut s = Seen::default();
        let events = self.events();
        let today = day::text(day::today());
        let mut last: HashMap<String, bool> = HashMap::new();
        for e in events {
            let key = format!("{}\t{}", e.from, e.text);
            match e.action.as_str() {
                "planned" | "dropped" => {
                    last.insert(key, false);
                }
                "asked" if e.to == "vague" => {
                    last.insert(key, true);
                }
                "left" | "refused" => {
                    if self.still_waits(&e, &today, since) {
                        last.insert(key, true);
                    }
                    if e.action == "left" && e.from == "outbox" {
                        if let Some(n) = e.near.as_deref().filter(|n| !n.is_empty()) {
                            s.near.insert(
                                e.text.clone(),
                                n.split(',')
                                    .filter(|p| !p.is_empty())
                                    .map(String::from)
                                    .collect(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        s.seen = last
            .into_iter()
            .filter(|(_, v)| *v)
            .map(|(k, _)| k)
            .collect();
        s
    }

    /// Does a left or refused line still wait, by its reason?
    fn still_waits(&self, e: &Event, today: &str, since: i64) -> bool {
        let why = e.why.as_deref().unwrap_or("");
        let named = |pre: &str| {
            why.strip_prefix(pre)
                .and_then(|r| r.split_once(':'))
                .map(|(p, _)| p.to_string())
        };
        if why.starts_with("paused: ") {
            return named("paused: ").is_some_and(|p| self.paused.contains(&p));
        }
        if why.starts_with("unfiled: ") {
            return named("unfiled: ").is_some_and(|p| self.held.contains_key(&p));
        }
        if why.starts_with("plan: ") {
            return true;
        }
        if why.starts_with("the board refused it: ") {
            return e.ts.get(..10) == Some(today);
        }
        crate::moment::instant(&e.ts).map_or(0, |t| t.as_second()) >= since
    }

    /// Leave each line that ends in `(row <id>)`, and each `(was <id>)` line of a held project, with the reopen
    /// that takes it back; mark every other `(was <id>)` line untyped. Returns the rest.
    pub(super) fn leave_row_refs(&mut self, lines: Vec<Line>) -> Vec<Line> {
        let (row, was) = (Ere::new(ROW_REF), Ere::new(WAS));
        let mut rest = Vec::new();
        for mut l in lines {
            let mode = self.held.get(&l.from).cloned();
            if l.from != "outbox" && row.is_match(&l.text) {
                let r = row.group(&l.text, 1);
                let why = format!("names its row {r}, returned for you to look at: notes ptask {} reopen --why <why> {r} takes it back", l.from);
                self.left(&l.from, &l.text, &why);
            } else if let (true, Some(mode), true) =
                (l.from != "outbox", mode, was.is_match(&l.text))
            {
                let (r, p) = (was.group(&l.text, 1), &l.from);
                let why = format!("unfiled: {p}: unfiled as {r} while {p}'s dispatch switch reads {mode}, so it waits here, not filed again: notes ptask {p} reopen --why <why> {r} takes it back");
                self.left(&l.from, &l.text, &why);
            } else {
                l.typed &= !was.is_match(&l.text);
                rest.push(l);
            }
        }
        rest
    }

    /// Drop each line that copies a queue item's story: an epic's verify from a session or runner,
    /// and a `check(validate): ...` line whose validate item is live or done in agent-queue. A
    /// line agent-queue could not answer for, or whose drop failed, is held out of this pass and
    /// fails it (false). Returns the flag and the rest.
    pub(super) fn drop_item_lines(&mut self, lines: Vec<Line>) -> (bool, Vec<Line>) {
        let mut ok = true;
        let mut rest = Vec::new();
        for l in lines {
            if verify_line(&l) {
                if !self.drop_session(&l.from, &l.raw, &l.text, VERIFY_WHY) {
                    self.kept += 1;
                    ok = false;
                }
                continue;
            }
            if !validate_line(&l) {
                rest.push(l);
                continue;
            }
            match self.validate_item_why(&l.text, &l.details) {
                Ok(Some(why)) => {
                    if !self.drop_session(&l.from, &l.raw, &l.text, &why) {
                        self.kept += 1;
                        ok = false;
                    }
                }
                Ok(None) => rest.push(l),
                Err(why) => {
                    self.say(&format!(
                        "validate: {why}; leaving the line for the next sweep"
                    ));
                    self.why(&format!("validate: {why}"));
                    self.kept += 1;
                    ok = false;
                }
            }
        }
        (ok, rest)
    }
}

/// Why an epic's verify line is dropped: fleet-dispatch's reconcile_epics queues the verify item
/// and queues it again on its next pass when none is live or spent, so the item is the verify's
/// one record. Its story row, sent to the outbox, is a copy the intake gate would keep in
/// improvements.md, where it outlives the item (epic-verify-never-improvement).
const VERIFY_WHY: &str =
    "an epic's verify is its agent-queue item, which fleet-dispatch's reap queues";

/// The story row of an epic's verify item (`check(epics): verify <epic> ... #of/<epic>`,
/// [`crate::gate::verify_check`]) from a session or runner. Another `check(epics)` line, such as a
/// gap a verify files, goes on to the model, and a line a person typed is theirs and stays.
fn verify_line(l: &Line) -> bool {
    Ere::new(super::line::SESSION_RE).is_match(&l.text) && crate::gate::verify_check(&l.text)
}

/// A validate item's story row: `check(validate):` (leading tags aside), from a session or with a
/// validate item named in its details. A line a person typed is theirs and stays.
fn validate_line(l: &Line) -> bool {
    let bare = Ere::new(fleet::board_keys::BOARD_TAGS_ERE).replace(&l.text, "", false);
    Ere::new(VALIDATE_LINE).is_match(&bare)
        && (Ere::new(super::line::SESSION_RE).is_match(&l.text)
            || l.details.iter().any(|d| {
                Ere::new("^item:[[:space:]]+validate-").is_match(d)
                    || d.contains("This is agent-queue item validate-")
            }))
}

impl Pass {
    /// Why a validate line is dropped: its item, else any item reviewing its PR, live or done in
    /// agent-queue. Ok(None): none is; Err: agent-queue did not read, so the line is held.
    fn validate_item_why(&self, text: &str, details: &[String]) -> Result<Option<String>, String> {
        let (slug, pr) = validate_refs(text, details);
        let q = |args: &[&str]| super::run_cmd(self.tool("agent-queue").args(args), None);
        if !slug.is_empty() {
            let o: Out = q(&["show", &slug, "--json"]);
            match o.code {
                0 => {
                    let v: serde_json::Value = serde_json::from_str(&o.out)
                        .map_err(|_| format!("agent-queue show {slug} did not parse"))?;
                    if pr_ok(&v, &pr) {
                        return Ok(Some(why_line(&v)));
                    }
                }
                1 => {}
                c => return Err(format!("agent-queue show {slug} failed (exit {c})")),
            }
        }
        if pr.is_empty() {
            return Ok(None);
        }
        let o = q(&[
            "list",
            "--json",
            "--state",
            "all",
            "--since",
            "2000-01-01",
            "--keys",
            "slug,status,review_pr",
        ]);
        if !o.ok() {
            return Err(format!("agent-queue list failed (exit {})", o.code));
        }
        let mut items = Vec::new();
        for v in serde_json::Deserializer::from_str(&o.out).into_iter::<serde_json::Value>() {
            match v.map_err(|_| "agent-queue list did not parse".to_string())? {
                serde_json::Value::Array(a) => items.extend(a),
                v => items.push(v),
            }
        }
        items.retain(|v| pr_ok(v, &pr));
        items.sort_by_key(|v| v["state"] == "done");
        Ok(items.first().map(why_line))
    }
}

/// Does item `v` review `pr` (any PR when empty) and stand queued, running, in review or done?
fn pr_ok(v: &serde_json::Value, pr: &str) -> bool {
    let rp = super::field(v, "review_pr").to_ascii_lowercase();
    !rp.is_empty()
        && matches!(
            super::field(v, "state"),
            "queued" | "running" | "review" | "done"
        )
        && (pr.is_empty() || rp == pr || (!pr.contains('/') && rp.ends_with(&format!("/{pr}"))))
}

fn why_line(v: &serde_json::Value) -> String {
    let state = match (super::field(v, "state"), super::field(v, "status")) {
        ("done", "") => "done".to_string(),
        ("done", s) => format!("done ({s})"),
        (s, _) => s.to_string(),
    };
    format!(
        "already in agent-queue: validate item {} is {state} for {}",
        super::field(v, "slug"),
        super::field(v, "review_pr")
    )
}

/// (slug, PR) a validate line names, each empty for none: the slug from the details' last `item:`
/// line, their first brief sentence, else a validate-* word of the text; the text's PR wins, the
/// details adding only the owner of that same PR, or naming one when the text does not.
fn validate_refs(text: &str, details: &[String]) -> (String, String) {
    let item = details.iter().rev().find_map(|d| {
        let r = d.strip_prefix("item:")?;
        let s = r.trim();
        (r.starts_with(char::is_whitespace) && slug_ok(s)).then(|| s.to_string())
    });
    let brief = || {
        details.iter().find_map(|d| {
            d.match_indices("This is agent-queue item ")
                .find_map(|(i, m)| {
                    let r = &d[i + m.len()..];
                    let n = r.find(|c| !SLUG_CHARS.contains(c)).unwrap_or(r.len());
                    (r[n..].starts_with(':') && slug_ok(&r[..n])).then(|| r[..n].to_string())
                })
        })
    };
    let word = || {
        Ere::new("(^|[[:space:],(])validate-[a-z0-9][a-z0-9._-]*")
            .each(text)
            .into_iter()
            .find_map(|m| {
                let s = m
                    .trim_start_matches(|c: char| c.is_whitespace() || c == ',' || c == '(')
                    .trim_end_matches(['.', '_', '-']);
                slug_ok(s).then(|| s.to_string())
            })
    };
    let slug = item.or_else(brief).or_else(word).unwrap_or_default();
    let named: Vec<String> = details.iter().flat_map(|d| full_prs(d)).collect();
    let short = refs(text, "[A-Za-z0-9._-]+#[0-9]+").into_iter().next();
    let pr = full_prs(text).into_iter().next().or_else(|| match &short {
        Some(s) => {
            let tail = format!("/{}", s.to_ascii_lowercase());
            Some(
                named
                    .iter()
                    .find(|n| n.to_ascii_lowercase().ends_with(&tail))
                    .cloned()
                    .unwrap_or_else(|| s.clone()),
            )
        }
        None => named.first().cloned(),
    });
    (slug, pr.unwrap_or_default().to_ascii_lowercase())
}

/// A slug as agent-queue writes one: lowercase words, starting and ending alphanumeric.
fn slug_ok(s: &str) -> bool {
    let alnum = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    alnum(s.chars().next()) && alnum(s.chars().last()) && s.chars().all(|c| SLUG_CHARS.contains(c))
}

fn full_prs(t: &str) -> Vec<String> {
    refs(t, "[A-Za-z0-9._-]+/[A-Za-z0-9._-]+#[0-9]+")
}

/// Each `re` match of `t` standing as its own word: not after a letter, digit or `._/#-`.
fn refs(t: &str, re: &str) -> Vec<String> {
    let lead = |c: char| !(c.is_ascii_alphanumeric() || "._/#-".contains(c));
    Ere::new(&format!("(^|[^A-Za-z0-9._/#-]){re}"))
        .each(t)
        .into_iter()
        .map(|m| m.strip_prefix(lead).map(String::from).unwrap_or(m))
        .collect()
}

/// The event log's lines that parse as events; a blank or torn line is skipped.
fn parse_events(text: &str) -> Vec<Event> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Event>(l).ok())
        .collect()
}

#[cfg(test)]
mod steps;
#[cfg(test)]
mod tests {
    use super::*;

    fn d(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// An epic's verify story row has its agent-queue item as its record. Dropped before the
    /// model, it reaches no improvements.md and no board. Dry, so the drop writes nothing.
    #[test]
    fn a_verify_story_row_is_dropped_before_the_model_and_other_lines_go_on() {
        let l = |from: &str, text: &str| Line {
            from: from.into(),
            raw: format!("- [ ] {text}"),
            text: text.into(),
            ..Default::default()
        };
        let lines = vec![
            l("outbox", "#agent #from/fleet-dispatch #p:scratch check(epics): verify sc-7 the menu opens #high #of/sc-7 #needs/lease #owner/agent"),
            l("scratch", "#agent #from/fleet-dispatch check(epics): verify sc-8 the lobby loads #high #of/sc-8 #owner/agent"),
            // another session's check(epics) line, not a verify: the model judges it
            l("scratch", "#agent #from/ab12cd34 check(epics): a nicer summary line for each epic #owner/agent"),
            // a person's own words are theirs
            l("scratch", "check(epics): verify sc-9 the pause menu #of/sc-9"),
        ];
        let mut p = Pass {
            dry: true,
            ..Default::default()
        };
        let (ok, rest) = p.drop_item_lines(lines.clone());
        assert!(ok);
        assert_eq!(p.dropped, 2);
        assert_eq!(rest, lines[2..].to_vec());
    }

    #[test]
    fn validate_refs_reads_the_item_line_then_the_brief_then_the_text() {
        assert_eq!(
            validate_refs(
                "check(validate): x",
                &d(&["item: validate-a-1", "item: validate-b-2 "])
            )
            .0,
            "validate-b-2"
        );
        assert_eq!(
            validate_refs("x", &d(&["This is agent-queue item validate-c: a review"])).0,
            "validate-c"
        );
        assert_eq!(
            validate_refs("check(validate): (validate-d-9.) go", &[]).0,
            "validate-d-9"
        );
        assert_eq!(
            validate_refs("no slug here", &d(&["item:validate-x"])).0,
            ""
        );
    }

    #[test]
    fn the_texts_pr_wins_and_the_details_add_its_owner() {
        assert_eq!(
            validate_refs("check .dotfiles#6593", &d(&["see kb/.dotfiles#6593"])).1,
            "kb/.dotfiles#6593"
        );
        assert_eq!(validate_refs("check repo#12", &[]).1, "repo#12");
        assert_eq!(validate_refs("check O/R#7 and o/r#8", &[]).1, "o/r#7");
        assert_eq!(validate_refs("x", &d(&["pr o/r#3"])).1, "o/r#3");
        assert_eq!(validate_refs("a/repo#1", &[]).1, "a/repo#1");
    }

    #[test]
    fn pr_ok_matches_a_bare_repo_by_its_tail_and_needs_a_live_state() {
        let v = serde_json::json!({"slug": "validate-x", "state": "done", "status": "ok", "review_pr": "kb/.dotfiles#5"});
        assert!(pr_ok(&v, ".dotfiles#5") && pr_ok(&v, "") && !pr_ok(&v, "other/.dotfiles#5"));
        assert_eq!(
            why_line(&v),
            "already in agent-queue: validate item validate-x is done (ok) for kb/.dotfiles#5"
        );
        assert!(!pr_ok(
            &serde_json::json!({"state": "dropped", "review_pr": "a/b#1"}),
            ""
        ));
    }

    #[test]
    fn a_validate_line_needs_a_session_or_a_validate_item() {
        let l = |t: &str, det: &[&str]| Line {
            text: t.into(),
            details: d(det),
            ..Default::default()
        };
        assert!(validate_line(&l("#high check(validate): x #from/s1", &[])));
        assert!(validate_line(&l(
            "check(validate): x",
            &["item: validate-a"]
        )));
        assert!(!validate_line(&l("check(validate): x", &[])));
        assert!(!validate_line(&l("fix: check(validate): x #from/s1", &[])));
    }

    #[test]
    fn a_held_projects_was_line_is_left_and_others_go_untyped() {
        let mut p = Pass {
            dry: true,
            ..Default::default()
        };
        p.held.insert("a".into(), "off".into());
        let l = |from: &str, t: &str| Line {
            from: from.into(),
            text: t.into(),
            typed: true,
            ..Default::default()
        };
        let rest = p.leave_row_refs(vec![
            l("a", "x (was ar-1)"),
            l("b", "y (was ar-2)"),
            l("b", "z (row ar-3)"),
            l("outbox", "w (row ar-4)"),
            l("b", "t (row ar-5, PR #12) #high #owner/agent"),
            l(
                "b",
                "a phase whose row waits (row ar-6, #after/ar-7) was started #high",
            ),
            l("b", "waits on P2 (row ar-8), since it calls it"),
        ]);
        assert_eq!(
            rest.iter()
                .map(|l| (l.text.as_str(), l.typed))
                .collect::<Vec<_>>(),
            [
                ("y (was ar-2)", false),
                ("w (row ar-4)", true),
                (
                    "a phase whose row waits (row ar-6, #after/ar-7) was started #high",
                    true
                ),
                ("waits on P2 (row ar-8), since it calls it", true),
            ]
        );
    }

    #[test]
    fn events_skip_a_torn_line() {
        let ok = r#"{"ts":"t","action":"asked","from":"outbox","text":"a"}"#;
        let ev = parse_events(&format!("{ok}\n{{\"ts\":\"t\",\"act\n\n{ok}\n"));
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].text, "a");
    }

    /// A pass reading the event log `events` (action, from, to, text, why, near), all at `ts`, and
    /// its seen map for a router changed at `since`. Board `off` is paused and its dispatch held.
    fn seen_of(name: &str, ts: &str, since: i64, events: &[[&str; 6]]) -> Seen {
        let dir = std::env::temp_dir().join(format!("triage-seen-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let record = dir.join("ingest.jsonl");
        let text: String = events
            .iter()
            .map(|[action, from, to, text, why, near]| {
                let e = serde_json::json!({"ts": ts, "action": action, "from": from, "to": to, "text": text, "why": why, "near": near});
                format!("{e}\n")
            })
            .collect();
        std::fs::write(&record, text).unwrap();
        let mut p = Pass {
            record,
            paused: vec!["off".into()],
            ..Default::default()
        };
        p.held.insert("off".into(), "off".into());
        let s = p.record_seen(since);
        std::fs::remove_dir_all(&dir).unwrap();
        s
    }

    const OLD: &str = "2026-12-01T00:00:00Z";
    const OLD_S: i64 = 1_796_083_200; // OLD in epoch seconds

    #[test]
    fn a_line_waits_by_the_reason_it_was_left_for() {
        let left = |text, why| ["left", "b", "", text, why, ""];
        let events = [
            left("paused", "paused: off: x"),
            left("reopened", "paused: on: x"),
            left("unfiled", "unfiled: off: x"),
            left("switched on", "unfiled: on: x"),
            left("the planner's", "plan: x"),
            left("refused long ago", "the board refused it: x"),
            left("left", "no such work"),
        ];
        let waits = |s: &Seen| {
            let t = events.iter().map(|e| e[3]);
            t.filter(|t| s.has("b", t)).collect::<Vec<_>>()
        };
        let reasons = ["paused", "unfiled", "the planner's"];
        let newer = seen_of("newer", OLD, OLD_S + 1, &events);
        assert_eq!(waits(&newer), reasons);
        // no newer router: what it passed over is passed over still
        let same = seen_of("same", OLD, OLD_S, &events);
        assert_eq!(waits(&same), [&reasons[..], &["left"]].concat());
        assert!(!same.has("outbox", "left"));
    }

    #[test]
    fn a_line_the_board_refused_waits_out_the_day() {
        let today = format!("{}T00:00:00Z", day::text(day::today()));
        let why = "the board refused it: x";
        let s = seen_of(
            "today",
            &today,
            i64::MAX,
            &[["refused", "b", "", "t", why, ""]],
        );
        assert!(s.has("b", "t"));
    }

    #[test]
    fn a_line_waits_on_its_vague_ask_until_it_is_dropped_or_planned() {
        let events = [
            ["asked", "b", "vague", "asked", "a-1", ""],
            ["asked", "b", "", "which project", "a-2", ""],
            ["asked", "b", "vague", "dropped", "a-1", ""],
            ["dropped", "b", "", "dropped", "", ""],
            ["left", "b", "", "planned", "plan: x", ""],
            ["planned", "b", "", "planned", "", ""],
        ];
        let s = seen_of("asked", OLD, i64::MAX, &events);
        assert_eq!(s.seen, HashSet::from(["b\tasked".to_string()]));
    }

    #[test]
    fn only_a_left_outbox_line_remembers_where_its_neighbours_went() {
        let events = [
            ["left", "outbox", "", "a", "x", "p,,q"],
            ["left", "outbox", "", "none", "x", ""],
            ["refused", "outbox", "", "refused", "x", "p"],
            ["left", "b", "", "inbox", "x", "p"],
        ];
        let s = seen_of("near", OLD, i64::MAX, &events);
        assert_eq!(s.near, HashMap::from([("a".to_string(), d(&["p", "q"]))]));
    }

    #[test]
    fn a_slug_is_lower_case_words_that_end_in_a_letter_or_digit() {
        for ok in ["validate-a.b_1", "a"] {
            assert!(slug_ok(ok), "{ok}");
        }
        for bad in ["", "-a", "a-", "a/b", "aBc"] {
            assert!(!slug_ok(bad), "{bad}");
        }
    }
}
