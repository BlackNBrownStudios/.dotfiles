//! The stalled reads of open rows (P226 of the port plan), which the Sentinel watches
//! `sprint-stalled` and `requested-stalled` sample: no event says a row nobody started is still
//! unstarted. Both read rows as suggest does, verdicts ignored, since a verdict holding a row, or no
//! worker taking it, is the stall itself; each line names the row's last verdict. A promote or
//! dispatch hold is deliberate, so nothing trips. A failed read is `unreadable:` and exit 2
//! (Sentinel's UNKNOWN), never a trip. The exit is 1 when a row is named.
//!
//! sprint-stalled: an agent row of an open sprint left DISPATCH_STARVED_MIN minutes with no live
//! queue item and no gate or switch it waits on. First sightings live in the store's
//! sprint-stalled.tsv; a row that stops being one counts again from its next sighting. Why: on
//! 2026-11-21 v0.5.5 held 25 open rows, none queued, and nothing paged (ar-4333).
//!
//! requested-stalled: a #requested agent row the human asked for, 72h or longer past its board date
//! with no live queue item and nothing that holds it on purpose. A row the walk does not list has
//! its gates read from its board tags, and its project's reason (ar-6888, ar-9843).
//!
//! Its `fleet-dispatch store` ops:
//! sprint-stalled                        stdin `gates GS GS idle`
//! requested-stalled --ingest F          stdin as above; F is notes' ingest record
//! asker-map --ingest F                  {row id: "human" | "agent"}, whose words a #requested row is
//! plan-wait                             why a #plan row waits (row-state says it too)
//! unlisted-projects -- <project>...     `<project> TAB <why>` for each one dispatch leaves out; exit 1 when a read fails

use super::op::Ops;
use super::suggest::word;
use super::walk::Workers;
use super::{candidates, covered, rowfacts, sys, verbs};
use crate::call::{emit, need, say, Call};
use crate::dispatch_conf::{dir, Conf};
use crate::json::{self, Value};
use crate::var;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

pub(super) const OPS: &Ops = &[
    ("sprint-stalled", &[], 0, |c| {
        answer(sprint_stalled(&c.stdin_text()?))
    }),
    ("requested-stalled", &["--ingest"], 0, |c| {
        let ingest = need(c, "--ingest")?;
        answer(requested_stalled(&c.stdin_text()?, ingest))
    }),
    ("asker-map", &["--ingest"], 0, asker_map),
    ("plan-wait", &[], 0, |_| {
        emit(plan_wait());
        Ok(0)
    }),
    ("unlisted-projects", &[], usize::MAX, unlisted),
];

/// mechanism: the age a human-asked row is reported at (priority.md: urgent means this week)
const REQUESTED_MAX_H: i64 = 72;

/// A row's `(project, key)`.
type Id = (String, String);

/// An `Err` is the why of a read that failed.
fn answer(r: Result<i32, String>) -> Result<i32, String> {
    Ok(r.unwrap_or_else(|why| {
        emit(format!("unreadable: {why}"));
        2
    }))
}

fn id_of(v: &Value) -> Id {
    (word(v, "project").into(), word(v, "key").into())
}

fn paused() -> bool {
    ["promote", "dispatch"].iter().any(|s| verbs::held(s))
}

/// The reads every stalled read starts from.
struct Reads {
    /// The rows a live queue item names in `row:` or `takes:`.
    linked: HashSet<Id>,
    /// `notes board --json`, as text and parsed.
    board_text: String,
    board: Value,
    gates: candidates::Gates,
}

fn reads(input: &str) -> Result<Reads, String> {
    let failed = var("GATES_FAILED");
    if !failed.is_empty() {
        return Err(failed);
    }
    let list = sys::queue_read(&["list", "--json"]);
    if !list.ok() {
        return Err("agent-queue list --json failed".into());
    }
    let r = sys::read(&["notes", "board", "--json"], None);
    let board = r
        .ok()
        .then(|| json::parse(&r.out))
        .flatten()
        .filter(|b| b.get("rows").is_some())
        .ok_or("notes board --json failed or has no rows")?;
    // With no worker every row would read as no worker's, and an empty walk would wipe the sightings.
    let workers = var("DISPATCH_WORKERS");
    match Workers::load(Path::new(&workers), i64::MAX) {
        Ok(w) if !w.0.is_empty() => {}
        other => {
            if let Err(why) = other {
                say(sys::TOOL, &why);
            }
            return Err(format!("no workers in {workers}"));
        }
    }
    let gates = input.split('\x1d').next().unwrap_or("");
    Ok(Reads {
        linked: linked(&list.out),
        board_text: r.out,
        board,
        gates: candidates::Gates::parse(gates),
    })
}

fn linked(list: &str) -> HashSet<Id> {
    let mut out = HashSet::new();
    let live = list
        .lines()
        .filter_map(json::parse)
        .filter(|it| word(it, "state") != "done");
    for it in live {
        let rows = std::iter::once(word(&it, "row")).chain(word(&it, "takes").split(' '));
        out.extend(
            rows.filter_map(|r| r.split_once(':'))
                .map(|(p, k)| (p.to_string(), k.to_string())),
        );
    }
    out
}

/// suggest's walk; Err when it could not list, said.
fn walk(input: &str) -> Result<Vec<Value>, ()> {
    match candidates::listing(input) {
        Ok((0, rows)) => Ok(rows),
        Ok(_) => Err(()),
        Err(why) => {
            say(sys::TOOL, &why);
            Err(())
        }
    }
}

/// "verdict[: reason]" of each agent row's last line in VERDICTS.
fn last_verdicts() -> HashMap<Id, String> {
    let text = std::fs::read(var("VERDICTS")).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(json::parse)
        .filter(|v| word(v, "owner") == "agent")
        .map(|v| {
            let (said, why) = (word(&v, "verdict"), word(&v, "reason"));
            let line = if why.is_empty() {
                said.to_string()
            } else {
                format!("{said}: {why}")
            };
            (id_of(&v), line)
        })
        .collect()
}

fn verdict_tail(last: Option<&String>) -> String {
    last.map_or_else(
        || "; never judged".to_string(),
        |v| format!("; last verdict {v}"),
    )
}

/// Why a #plan row waits: inbox-plan splits it, and when that runner is off or its override is
/// malformed (`agentctl enabled` exit 1) the line adds agentctl's own words, since nothing splits
/// the row until it is fixed (ar-6987). Any other failure (no agentctl) keeps the plain line.
fn plan_wait() -> String {
    let mut s = "#plan, waits on inbox-plan".to_string();
    let ran = crate::output(
        Command::new("agentctl")
            .args(["enabled", "inbox-plan"])
            .stdin(Stdio::null()),
    );
    if let Ok(o) = ran {
        if o.status.code() == Some(1) {
            let why = String::from_utf8_lossy(&o.stderr);
            s += &format!(", but {}", why.trim_end_matches('\n').replace(';', ","));
        }
    }
    s
}

/// The first sighting of `id` in the sightings file.
fn first_seen(sightings: &str, id: &Id) -> Option<i64> {
    sightings.lines().find_map(|l| {
        let mut f = l.split('\t');
        ((f.next()?, f.next()?) == (id.0.as_str(), id.1.as_str()))
            .then(|| f.next()?.parse().ok())
            .flatten()
    })
}

fn sprint_line(row: &Value, min: i64, plan: &str, last: Option<&String>) -> String {
    let (project, key) = id_of(row);
    let uncommitted = if row.at("uncommitted").as_f64() == Some(1.0) {
        ", uncommitted"
    } else {
        ""
    };
    let mut line = format!("  {key} ({project}{uncommitted}, {min} min)");
    let nobody = word(row, "nobody");
    if !nobody.is_empty() {
        line += &format!("; no worker takes it: {nobody}");
    }
    if row.at("plan") == &Value::Bool(true) {
        line += &format!("; {plan}");
    }
    line + &verdict_tail(last)
}

/// The agent rows of an open sprint the walk says nothing holds back. The walk reads every row, so
/// with no open sprint row nobody has started it is skipped.
fn sprint_open(board_text: &str, input: &str) -> Result<Vec<Value>, String> {
    if !rowfacts::sprint_rows(board_text)
        .iter()
        .any(|l| l.starts_with("project\t"))
    {
        return Ok(Vec::new());
    }
    let mut open = walk(input).map_err(|()| "the candidates walk failed")?;
    open.retain(|r| {
        r.at("sprint").as_f64() == Some(0.0)
            && word(r, "owner") == "agent"
            && word(r, "gate_wait").is_empty()
            && word(r, "off").is_empty()
    });
    Ok(open)
}

/// What one sample makes of the open sprint rows.
struct Sightings<'a> {
    /// The sightings file to write.
    seen: String,
    unowned: usize,
    /// Each row unowned for `min` minutes, with its age in minutes.
    stalled: Vec<(&'a Value, i64)>,
}

fn sight<'a>(
    open: &'a [Value],
    linked: &HashSet<Id>,
    before: &str,
    now: i64,
    min: i64,
) -> Sightings<'a> {
    let mut s = Sightings {
        seen: String::new(),
        unowned: 0,
        stalled: Vec::new(),
    };
    for row in open {
        let id = id_of(row);
        if id.1.is_empty() || linked.contains(&id) {
            continue;
        }
        let first = first_seen(before, &id).unwrap_or(now);
        s.seen += &format!("{}\t{}\t{first}\n", id.0, id.1);
        s.unowned += 1;
        if now - first >= min * 60 {
            s.stalled.push((row, (now - first) / 60));
        }
    }
    s
}

fn report_sprint(stalled: &[(&Value, i64)], min: i64) {
    let (last, plan) = (last_verdicts(), plan_wait());
    emit(format!(
        "open sprint rows with no queue item, no session and nothing they wait on for {min}+ min:"
    ));
    for (row, age) in stalled {
        emit(sprint_line(row, *age, &plan, last.get(&id_of(row))));
    }
    if let Ok(Some(line)) = verbs::stopped_line(false) {
        emit(line);
    }
    let keys: Vec<&str> = stalled.iter().map(|(r, _)| word(r, "key")).collect();
    emit(format!(
        "{} open sprint row(s) stalled: {} (fleet-dispatch suggest says why each waits)",
        keys.len(),
        keys.join(", ")
    ));
}

fn sprint_stalled(input: &str) -> Result<i32, String> {
    let dir = dir();
    let seen_file = dir.join("sprint-stalled.tsv");
    let cannot = |e: std::io::Error| format!("{}: {e}", seen_file.display());
    std::fs::create_dir_all(&dir).map_err(cannot)?;
    if paused() {
        let _ = std::fs::remove_file(&seen_file);
        emit("promote or dispatch is held (agent-hold), so no sprint row is stalled");
        return Ok(0);
    }
    let reads = reads(input)?;
    if reads.board.get("sprints").is_none() {
        return Err("notes board --json failed or has no sprints".into());
    }
    let min = Conf::load().and_then(|c| c.whole("DISPATCH_STARVED_MIN"))?;
    let open = sprint_open(&reads.board_text, input)?;
    let before = std::fs::read_to_string(&seen_file).unwrap_or_default();
    let s = sight(&open, &reads.linked, &before, crate::clock::now(), min);
    agent_core::files::replace_private(&seen_file, s.seen.as_bytes()).map_err(cannot)?;
    if s.stalled.is_empty() {
        emit(format!("no open sprint row has gone {min} min with no queue item, session or gate ({} unowned for less)", s.unowned));
        return Ok(0);
    }
    report_sprint(&s.stalled, min);
    Ok(1)
}

/// {row id: "human" | "agent"} of notes' ingest record. human: an event in the human's words, a
/// `want` of focus, voice, request or meeting (their own surfaces, whoever relays them), `--want
/// human` added outside any agent session by no named tool, or #requested written by the human's
/// own hand. agent: the row was added or filed and none of those (a session's or item's `--want
/// human` follow-up, the outbox, the machine channels). A row the record does not reach is in
/// neither, so its #requested keeps its word.
fn askers(record: &str) -> BTreeMap<String, &'static str> {
    let mut out = BTreeMap::new();
    for e in record.lines().filter_map(json::parse) {
        let id = word(&e, "id");
        if id.is_empty() {
            continue;
        }
        let (want, by, action) = (word(&e, "want"), word(&e, "by"), word(&e, "action"));
        let hand = word(&e, "session_id").is_empty() && matches!(by, "" | "human");
        let said = ["text", "row", "why"]
            .iter()
            .map(|k| word(&e, k))
            .find(|s| !s.is_empty())
            .unwrap_or("");
        let human = matches!(want, "focus" | "voice" | "request" | "meeting")
            || (hand && want == "human" && matches!(action, "added" | "dup"))
            || (hand && by == "human" && said.contains("#requested"));
        if human {
            out.insert(id.to_string(), "human");
        } else if matches!(action, "added" | "filed") {
            out.entry(id.to_string()).or_insert("agent");
        }
    }
    out
}

fn record(ingest: &str) -> BTreeMap<String, &'static str> {
    askers(&String::from_utf8_lossy(
        &std::fs::read(ingest).unwrap_or_default(),
    ))
}

fn asker_map(c: &Call) -> Result<i32, String> {
    let map = record(need(c, "--ingest")?)
        .into_iter()
        .map(|(id, who)| (id, Value::Str(who.into())))
        .collect();
    emit(Value::Obj(map).to_json());
    Ok(0)
}

/// An open #requested agent row old enough to report.
struct Aged {
    id: Id,
    hours: i64,
    tags: String,
}

fn is_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// The board's rows of `profiles` REQUESTED_MAX_H or more past their date; a row with no date, or
/// one that is no day, is skipped.
fn aged(
    board: &Value,
    askers: &BTreeMap<String, &'static str>,
    profiles: &str,
    now: i64,
) -> Vec<Aged> {
    let mut out = Vec::new();
    for r in board.at("rows").items() {
        let tagged = |t: &Value| t.as_str() == Some("requested");
        let since = word(r, "since");
        if !profiles.split_whitespace().any(|p| p == word(r, "profile"))
            || word(r, "owner") != "agent"
            || word(r, "state") != "open"
            || !(r.at("requested") == &Value::Bool(true) || r.at("tags").items().iter().any(tagged))
            || askers.get(word(r, "id")) == Some(&"agent")
            || !is_date(since)
        {
            continue;
        }
        let at = crate::clock::from_utc_iso(&format!("{since}T00:00:00Z")).unwrap_or(now);
        let hours = (now - at).div_euclid(3600);
        if hours < REQUESTED_MAX_H {
            continue;
        }
        let tags = r.get("tags_cased").unwrap_or_else(|| r.at("tags"));
        let tags: Vec<&str> = tags.items().iter().filter_map(Value::as_str).collect();
        out.push(Aged {
            id: (word(r, "project").into(), word(r, "id").into()),
            hours,
            tags: tags.join(" "),
        });
    }
    out
}

/// Whether the walk holds the row on purpose: an open gate or child, or a switch.
fn on_purpose(c: &Value) -> bool {
    !word(c, "gate_wait").is_empty()
        || !word(c, "off").is_empty()
        || (c.at("gated") == &Value::Bool(true) && word(c, "gates").contains("hold/"))
}

/// Why dispatch does not list a row, None when one of its gates holds it on purpose.
fn unlisted_row(a: &Aged, gates: &candidates::Gates, project_why: Option<&str>) -> Option<String> {
    let own: Vec<&str> = a
        .tags
        .split_whitespace()
        .filter(|t| gates.knows(t))
        .collect();
    if own.iter().any(|g| g.starts_with("hold/")) || !gates.wait(&own.join(" "), &a.id.1).is_empty()
    {
        return None;
    }
    Some(match project_why {
        Some(why) => format!("dispatch does not list project {}: {why}", a.id.0),
        None => "dispatch does not list it, though it lists its project".to_string(),
    })
}

/// Why each project with a row the walk left out is not listed, read once for them all.
fn project_reasons(
    rows: &[Aged],
    cands: &HashMap<Id, Value>,
) -> Result<HashMap<String, String>, String> {
    let mut absent: Vec<&str> = rows
        .iter()
        .filter(|a| !cands.contains_key(&a.id))
        .map(|a| a.id.0.as_str())
        .collect();
    absent.sort_unstable();
    absent.dedup();
    if absent.is_empty() {
        return Ok(HashMap::new());
    }
    let why = unlisted_projects(&absent).map_err(|e| {
        say(sys::TOOL, &e);
        "notes projects failed, so which projects dispatch lists is unknown"
    })?;
    Ok(why.into_iter().collect())
}

/// Why a row the walk lists has not started.
fn listed_row(c: &Value, plan: &std::cell::OnceCell<String>) -> String {
    match word(c, "nobody") {
        "" if c.at("plan") == &Value::Bool(true) => plan.get_or_init(plan_wait).clone(),
        "" => "listed and runnable, no pass started it".to_string(),
        nobody => format!("no worker takes it: {nobody}"),
    }
}

/// Each row that is a stall, as its key and its line.
fn requested_lines(
    rows: &[Aged],
    reads: &Reads,
    input: &str,
) -> Result<Vec<(String, String)>, String> {
    let cands: HashMap<Id, Value> = walk(input)
        .map_err(|()| "fleet-dispatch candidates failed")?
        .into_iter()
        .map(|c| (id_of(&c), c))
        .collect();
    let rows: Vec<&Aged> = rows
        .iter()
        .filter(|a| !cands.get(&a.id).is_some_and(on_purpose))
        .collect();
    let why_project = project_reasons(&rows, &cands)?;
    let (last, off) = (last_verdicts(), var("DISPATCH_OFF_PROJECTS"));
    let plan = std::cell::OnceCell::new();
    let mut out = Vec::new();
    for a in rows {
        if reads.linked.contains(&a.id) || off.split_whitespace().any(|p| p == a.id.0) {
            continue;
        }
        let why = match cands.get(&a.id) {
            Some(c) => Some(listed_row(c, &plan)),
            None => unlisted_row(
                a,
                &reads.gates,
                why_project.get(&a.id.0).map(String::as_str),
            ),
        };
        let Some(why) = why else { continue };
        let tail = verdict_tail(last.get(&a.id));
        let line = format!("  {} ({}, {}h): {why}{tail}", a.id.1, a.id.0, a.hours);
        out.push((a.id.1.clone(), line));
    }
    Ok(out)
}

fn requested_stalled(input: &str, ingest: &str) -> Result<i32, String> {
    if paused() {
        emit("promote or dispatch is held (agent-hold), so no requested row is stalled");
        return Ok(0);
    }
    let reads = reads(input)?;
    let rows = aged(
        &reads.board,
        &record(ingest),
        &var("DISPATCH_PROFILES"),
        crate::clock::now(),
    );
    if rows.is_empty() {
        emit(format!(
            "no open requested row has sat {REQUESTED_MAX_H}h unstarted"
        ));
        return Ok(0);
    }
    let found = requested_lines(&rows, &reads, input)?;
    if found.is_empty() {
        emit(format!("every requested row past {REQUESTED_MAX_H}h is started, queued, held on purpose or on an off project"));
        return Ok(0);
    }
    for (_, line) in &found {
        emit(line);
    }
    let keys: Vec<&str> = found.iter().map(|(k, _)| k.as_str()).collect();
    emit(format!(
        "{} requested row(s) unstarted past {REQUESTED_MAX_H}h: {} (fleet-dispatch suggest says why each waits)",
        keys.len(),
        keys.join(", ")
    ));
    Ok(1)
}

/// Each of `names` the walk leaves rows of out by the project's own gates, with why, in their order:
/// no lab project of DISPATCH_PROFILES, no lab stage, no repo mapped, no checkout here, or a draft,
/// which lists only its stage rollup rows and the rows under them. A failed read is an Err, never
/// "no lab stage" for a project that has one.
fn unlisted_projects(names: &[&str]) -> Result<Vec<(String, String)>, String> {
    let stages = var("LAB_STAGES");
    let ladder: Vec<&str> = stages.split_whitespace().collect();
    if ladder.is_empty() {
        return Err("unlisted_projects: no lab stages (notes projects --stages)".into());
    }
    let profiles = var("DISPATCH_PROFILES");
    let mut why: Vec<(String, String)> = names
        .iter()
        .map(|n| {
            let w = format!("it is no lab project of profile {profiles} (notes projects)");
            (n.to_string(), w)
        })
        .collect();
    let map = project_map::Registry::from_path(&sys::map_path());
    for profile in profiles.split_whitespace() {
        let list = sys::read(&["notes", "--profile", profile, "projects"], None);
        if !list.ok() {
            return Err(format!(
                "unlisted_projects: notes --profile {profile} projects failed"
            ));
        }
        for l in list.out.lines() {
            let mut f = l.split('\t');
            let (name, sheet) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
            // one already listed in full by an earlier profile stays listed
            let Some(slot) = why.iter_mut().find(|(n, w)| n == name && !w.is_empty()) else {
                continue;
            };
            let page = covered::front_page(sheet).ok_or_else(|| {
                format!("unlisted_projects: the lab stage of {name} could not be read")
            })?;
            let stage = covered::page_stage(&page, &ladder);
            let repo = map.as_ref().and_then(|m| m.repo_path(name));
            slot.1 = match (stage, repo) {
                (None, _) => format!("it has no lab stage ({})", ladder.join(", ")),
                (_, None) => "its project map names no repo".to_string(),
                (_, Some(r)) if !Path::new(r).is_dir() => {
                    format!("no checkout of {r} on {}", crate::hosts::short_name())
                }
                (Some(s), _) if !covered::dispatchable(s, &ladder) => format!(
                    "it is a draft (stage {s}): only its stage rollup rows and the rows under them dispatch"
                ),
                _ => String::new(),
            };
        }
    }
    why.retain(|(_, w)| !w.is_empty());
    Ok(why)
}

fn unlisted(c: &Call) -> Result<i32, String> {
    let names: Vec<&str> = c.words.iter().map(String::as_str).collect();
    match unlisted_projects(&names) {
        Ok(why) => {
            for (name, w) in why {
                emit(format!("{name}\t{w}"));
            }
            Ok(0)
        }
        Err(e) => {
            say(sys::TOOL, &e);
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_the_humans_by_their_words_and_an_agents_by_its_filing() {
        let record = [
            r#"{"id":"a","action":"added","want":"human","by":"agent","session_id":"s"}"#,
            r#"{"id":"b","action":"added","want":"human"}"#,
            r##"{"id":"c","action":"edited","by":"human","text":"fix #requested"}"##,
            r#"{"id":"d","action":"added","want":"voice","session_id":"s"}"#,
            r#"{"id":"e","action":"moved"}"#,
            r#"{"id":"b","action":"filed","by":"outbox"}"#,
            "torn",
        ]
        .join("\n");
        let who = askers(&record);
        let got: Vec<(&str, &str)> = who.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(
            got,
            [
                ("a", "agent"),
                ("b", "human"),
                ("c", "human"),
                ("d", "human")
            ]
        );
    }

    #[test]
    fn only_an_old_open_requested_agent_row_of_a_profile_is_aged() {
        let row = |id: &str, extra: &str| {
            format!(
                r#"{{"profile":"p","project":"g","owner":"agent","state":"open","id":"{id}",{extra}}}"#
            )
        };
        let old = r#""requested":true,"since":"2026-01-01","tags":["requested","hold/x"]"#;
        let board = json::parse(&format!(
            r#"{{"rows":[{},{},{},{}]}}"#,
            row("old", old),
            row("new", r#""tags":["requested"],"since":"2026-01-04""#),
            row("nodate", r#""requested":true,"since":"soon""#),
            row("theirs", old),
        ))
        .unwrap();
        let askers = BTreeMap::from([("theirs".to_string(), "agent")]);
        let now = crate::clock::from_utc_iso("2026-01-05T00:00:00Z").unwrap();
        let got = aged(&board, &askers, "p q", now);
        let ids: Vec<(&str, i64, &str)> = got
            .iter()
            .map(|a| (a.id.1.as_str(), a.hours, a.tags.as_str()))
            .collect();
        assert_eq!(ids, [("old", 96, "requested hold/x")]);
        assert!(aged(&board, &askers, "q", now).is_empty());
    }

    #[test]
    fn a_sighting_is_the_rows_own_and_a_live_item_links_its_row_and_takes() {
        let id = ("g".to_string(), "k-1".to_string());
        assert_eq!(first_seen("g\tk-10\t5\ng\tk-1\t7\n", &id), Some(7));
        assert_eq!(first_seen("h\tk-1\t7\n", &id), None);
        let list = "{\"state\":\"running\",\"row\":\"g:k-1\",\"takes\":\"g:k-2 h:k-3\"}\n{\"state\":\"done\",\"row\":\"g:k-4\"}";
        let mut got: Vec<Id> = linked(list).into_iter().collect();
        got.sort();
        let want = [("g", "k-1"), ("g", "k-2"), ("h", "k-3")];
        assert_eq!(got, want.map(|(p, k)| (p.to_string(), k.to_string())));
    }
}
