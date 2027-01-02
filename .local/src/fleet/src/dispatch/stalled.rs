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

use super::op::Ops;
use super::walk::Workers;
use super::{candidates, covered, rowfacts, sys, verbs};
use crate::dispatch_constants::DISPATCH_STARVED_MIN;
use fleet_base::call::{emit, need, say};
use fleet_base::json::{self, field, Value};
use fleet_base::var;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

pub(super) const OPS: &Ops = &[
    ("sprint-stalled", &[], 0, |c| {
        answer(sprint_stalled(&sys::dir(), &c.stdin_text()?))
    }),
    ("requested-stalled", &["--ingest"], 0, |c| {
        let ingest = need(c, "--ingest")?;
        answer(requested_stalled(&c.stdin_text()?, ingest))
    }),
];

/// mechanism: the age a human-asked row is reported at (priority.md: urgent means this week)
const REQUESTED_MAX_H: i64 = 72; // limit(size): bounds what the stalled report names; no work waits on it

/// A row's `(project, key)`.
pub(super) type Id = (String, String);

/// An `Err` is the why of a read that failed.
pub(super) fn answer(r: Result<i32, String>) -> Result<i32, String> {
    Ok(r.unwrap_or_else(|why| {
        emit(format!("unreadable: {why}"));
        2
    }))
}

pub(super) fn id_of(v: &Value) -> Id {
    (field(v, "project").into(), field(v, "key").into())
}

fn paused() -> bool {
    ["promote", "dispatch"].iter().any(|s| verbs::held(s))
}

/// The reads every stalled read, and row-state, starts from.
pub(super) struct Reads {
    /// `agent-queue list --json`.
    pub(super) items: Vec<Value>,
    /// The rows a live queue item names in `row:` or `takes:`.
    pub(super) linked: HashSet<Id>,
    /// `notes board --json --waiting`, as text and parsed.
    pub(super) board_text: String,
    pub(super) board: Value,
    pub(super) gates: candidates::Gates,
}

pub(super) fn reads(input: &str) -> Result<Reads, String> {
    let failed = var("GATES_FAILED");
    if !failed.is_empty() {
        return Err(failed);
    }
    let list = sys::queue_read(&["list", "--json"]);
    if !list.ok() {
        return Err("agent-queue list --json failed".into());
    }
    let r = sys::read(&["notes", "board", "--json", "--waiting"], None);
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
    let items: Vec<Value> = list.out.lines().filter_map(json::parse).collect();
    Ok(Reads {
        linked: linked(&items),
        items,
        board_text: r.out,
        board,
        gates: candidates::Gates::parse(gates),
    })
}

/// The rows the items that are not done name.
pub(super) fn linked<'a>(items: impl IntoIterator<Item = &'a Value>) -> HashSet<Id> {
    let mut out = HashSet::new();
    let live = items.into_iter().filter(|it| field(it, "state") != "done");
    for it in live {
        let rows = std::iter::once(field(it, "row")).chain(field(it, "takes").split(' '));
        out.extend(
            rows.filter_map(|r| r.split_once(':'))
                .map(|(p, k)| (p.to_string(), k.to_string())),
        );
    }
    out
}

/// suggest's walk over `board`, the `notes board --json` reads() holds; Err when it could not list,
/// said.
pub(super) fn walk(input: &str, board: &str) -> Result<Vec<Value>, ()> {
    match candidates::listing(candidates::Input::parse(input).reading(board)) {
        Ok((0, rows)) => Ok(rows),
        Ok(_) => Err(()),
        Err(why) => {
            say(sys::TOOL, &why);
            Err(())
        }
    }
}

/// "verdict[: reason]" of the last agent line in VERDICTS of each of `wanted`; None, said, when they do
/// not read: the rows are stalled whatever was last judged, so each is still named.
fn last_verdicts(wanted: &HashSet<&Id>) -> Option<HashMap<Id, String>> {
    let text = crate::dispatch_conf::verdicts_read(Path::new(&var("VERDICTS")))
        .map_err(|why| say(sys::TOOL, &why))
        .ok()?;
    let last = text
        .lines()
        .filter_map(json::parse)
        .filter(|v| field(v, "owner") == "agent")
        .filter_map(|v| {
            let id = id_of(&v);
            if !wanted.contains(&id) {
                return None;
            }
            let (said, why) = (field(&v, "verdict"), field(&v, "reason"));
            let line = if why.is_empty() {
                said.to_string()
            } else {
                format!("{said}: {why}")
            };
            Some((id, line))
        })
        .collect();
    Some(last)
}

fn verdict_tail(last: Option<&HashMap<Id, String>>, id: &Id) -> String {
    match last.map(|l| l.get(id)) {
        Some(Some(v)) => format!("; last verdict {v}"),
        Some(None) => "; never judged".to_string(),
        None => "; last verdict unread".to_string(),
    }
}

/// Why a #plan row waits: inbox-plan splits it, and when that runner is off or its override is
/// malformed (`agentctl enabled` exit 1) the line adds agentctl's own words, since nothing splits
/// the row until it is fixed (ar-6987). Any other failure (no agentctl) keeps the plain line.
pub(super) fn plan_wait() -> String {
    let mut s = "#plan, waits on inbox-plan".to_string();
    let ran = fleet_base::output(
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

fn sprint_line(row: &Value, min: i64, plan: &str, last: Option<&HashMap<Id, String>>) -> String {
    let id = id_of(row);
    let (project, key) = &id;
    let uncommitted = if row.at("uncommitted").as_f64() == Some(1.0) {
        ", uncommitted"
    } else {
        ""
    };
    let mut line = format!("  {key} ({project}{uncommitted}, {min} min)");
    let nobody = field(row, "nobody");
    if !nobody.is_empty() {
        line += &format!("; no worker takes it: {nobody}");
    }
    if row.at("plan") == &Value::Bool(true) {
        line += &format!("; {plan}");
    }
    line + &verdict_tail(last, &id)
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
    let mut open = walk(input, board_text).map_err(|()| "the candidates walk failed")?;
    open.retain(free_to_start);
    Ok(open)
}

/// Whether a listed row is an agent's in an open sprint with no gate and no switch it waits on.
fn free_to_start(r: &Value) -> bool {
    r.at("sprint").as_f64() == Some(0.0)
        && field(r, "owner") == "agent"
        && field(r, "gate_wait").is_empty()
        && field(r, "off").is_empty()
}

/// What one sample makes of the open sprint rows.
struct Sightings<'a> {
    /// The sightings file to write.
    seen: String,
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
        stalled: Vec::new(),
    };
    for row in open {
        let id = id_of(row);
        if id.1.is_empty() || linked.contains(&id) {
            continue;
        }
        let first = first_seen(before, &id).unwrap_or(now);
        s.seen += &format!("{}\t{}\t{first}\n", id.0, id.1);
        if now - first >= min * 60 {
            s.stalled.push((row, (now - first) / 60));
        }
    }
    s
}

fn report_sprint(stalled: &[(&Value, i64)], min: i64) {
    let ids: Vec<Id> = stalled.iter().map(|(r, _)| id_of(r)).collect();
    let (last, plan) = (last_verdicts(&ids.iter().collect()), plan_wait());
    emit(format!(
        "open sprint rows with no queue item, no session and nothing they wait on for {min}+ min:"
    ));
    for (row, age) in stalled {
        emit(sprint_line(row, *age, &plan, last.as_ref()));
    }
    if let Some(line) = verbs::stopped_line(false) {
        emit(line);
    }
    let keys: Vec<&str> = stalled.iter().map(|(r, _)| field(r, "key")).collect();
    emit(format!(
        "{} open sprint row(s) stalled: {} (fleet-dispatch suggest says why each waits)",
        keys.len(),
        keys.join(", ")
    ));
}

fn sprint_stalled(dir: &std::path::Path, input: &str) -> Result<i32, String> {
    let seen_file = dir.join("sprint-stalled.tsv");
    let cannot = |e: std::io::Error| format!("{}: {e}", seen_file.display());
    std::fs::create_dir_all(dir).map_err(cannot)?;
    if paused() {
        let _ = std::fs::remove_file(&seen_file);
        emit("promote or dispatch is held (agent-hold), so no sprint row is stalled");
        return Ok(0);
    }
    let reads = reads(input)?;
    if reads.board.get("sprints").is_none() {
        return Err("notes board --json failed or has no sprints".into());
    }
    let open = sprint_open(&reads.board_text, input)?;
    let before = crate::store::read_or_set_aside(&seen_file)
        .ok_or_else(|| format!("{}: unreadable, left as it is", seen_file.display()))?;
    let s = sight(
        &open,
        &reads.linked,
        &before,
        fleet_base::clock::now(),
        DISPATCH_STARVED_MIN,
    );
    agent_core::files::replace_private(&seen_file, s.seen.as_bytes()).map_err(cannot)?;
    if s.stalled.is_empty() {
        emit(format!("no open sprint row has gone {DISPATCH_STARVED_MIN} min with no queue item, session or gate ({} unowned for less)", s.seen.lines().count()));
        return Ok(0);
    }
    report_sprint(&s.stalled, DISPATCH_STARVED_MIN);
    Ok(1)
}

/// An open #requested agent row old enough to report.
struct Aged {
    id: Id,
    hours: i64,
    tags: Vec<String>,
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
        if !profiles
            .split_whitespace()
            .any(|p| p == field(r, "profile"))
            || field(r, "owner") != "agent"
            || field(r, "state") != "open"
            || !(r.at("requested") == &Value::Bool(true) || r.at("tags").items().iter().any(tagged))
            || askers.get(field(r, "id")) == Some(&"agent")
        {
            continue;
        }
        let Some(day) = fleet_base::clock::day_num(field(r, "since")) else {
            continue;
        };
        let hours = (now - day * 86400).div_euclid(3600);
        if hours < REQUESTED_MAX_H {
            continue;
        }
        let tags = r.get("tags_cased").unwrap_or_else(|| r.at("tags"));
        let tags = tags.items().iter().filter_map(Value::as_str);
        out.push(Aged {
            id: (field(r, "project").into(), field(r, "id").into()),
            hours,
            tags: tags.map(str::to_string).collect(),
        });
    }
    out
}

/// Whether the walk holds the row on purpose: an open gate or child, or a switch.
fn on_purpose(c: &Value) -> bool {
    !field(c, "gate_wait").is_empty()
        || !field(c, "off").is_empty()
        || (c.at("gated") == &Value::Bool(true) && field(c, "gates").contains("hold/"))
}

/// Why dispatch does not list a row, None when one of its gates holds it on purpose.
fn unlisted_row(a: &Aged, gates: &candidates::Gates, project_why: Option<&str>) -> Option<String> {
    let own: Vec<&str> = a
        .tags
        .iter()
        .map(String::as_str)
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
    rows: &[&Aged],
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
    let why = covered::unlisted_projects(&absent).map_err(|e| {
        say(sys::TOOL, &e);
        "notes projects failed, so which projects dispatch lists is unknown"
    })?;
    Ok(why.into_iter().map(|(p, why, _)| (p, why)).collect())
}

/// Why a row the walk lists has not started.
fn listed_row(c: &Value, plan: &std::cell::OnceCell<String>) -> String {
    match field(c, "nobody") {
        "" if c.at("plan") == &Value::Bool(true) => plan.get_or_init(plan_wait).clone(),
        "" => "listed and runnable, no pass started it".to_string(),
        nobody => format!("no worker takes it: {nobody}"),
    }
}

/// Each row that is a stall over the walk's `listed` rows, as its key and its line.
fn requested_lines(
    rows: &[Aged],
    reads: &Reads,
    listed: Vec<Value>,
) -> Result<Vec<(String, String)>, String> {
    let cands: HashMap<Id, Value> = listed.into_iter().map(|c| (id_of(&c), c)).collect();
    let off = var("DISPATCH_OFF_PROJECTS");
    let rows: Vec<&Aged> = rows
        .iter()
        .filter(|a| {
            !reads.linked.contains(&a.id)
                && !covered::turned_off(&off, &a.id.0)
                && !cands.get(&a.id).is_some_and(on_purpose)
        })
        .collect();
    let why_project = project_reasons(&rows, &cands)?;
    let last = last_verdicts(&rows.iter().map(|a| &a.id).collect());
    let plan = std::cell::OnceCell::new();
    let mut out = Vec::new();
    for a in rows {
        let why = match cands.get(&a.id) {
            Some(c) => Some(listed_row(c, &plan)),
            None => unlisted_row(
                a,
                &reads.gates,
                why_project.get(&a.id.0).map(String::as_str),
            ),
        };
        let Some(why) = why else { continue };
        let tail = verdict_tail(last.as_ref(), &a.id);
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
        &rowfacts::asker_record(ingest),
        &var("DISPATCH_PROFILES"),
        fleet_base::clock::now(),
    );
    if rows.is_empty() {
        emit(format!(
            "no open requested row has sat {REQUESTED_MAX_H}h unstarted"
        ));
        return Ok(0);
    }
    let listed = walk(input, &reads.board_text).map_err(|()| "fleet-dispatch candidates failed")?;
    let found = requested_lines(&rows, &reads, listed)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_never_judged_only_by_a_verdicts_log_that_reads() {
        let d = fleet_base::test_util::Scratch::new("stalled-fault");
        let file = d.join("verdicts.jsonl");
        let id: Id = ("p".into(), "a-1".into());
        let tail = || {
            let s = fleet_base::test_util::calls::Script::new();
            s.env("VERDICTS", &file.to_string_lossy());
            verdict_tail(last_verdicts(&HashSet::from([&id])).as_ref(), &id)
        };
        assert_eq!(tail(), "; never judged");
        let line = r#"{"project":"p","owner":"agent","key":"a-1","verdict":"skip","reason":"big"}"#;
        std::fs::write(&file, line).unwrap();
        assert_eq!(tail(), "; last verdict skip: big");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert_eq!(tail(), "; last verdict unread");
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
            r#"{{"rows":[{},{},{},{},{},{},{},{}]}}"#,
            row("old", old),
            // A tag asks as the field does, and the limit itself is past it.
            row("edge", r#""tags":["requested"],"since":"2026-01-02""#),
            row("unasked", r#""tags":["hold/x"],"since":"2026-01-01""#),
            row("human", old).replace(r#""owner":"agent""#, r#""owner":"human""#),
            row("done", old).replace(r#""state":"open""#, r#""state":"done""#),
            row("new", r#""tags":["requested"],"since":"2026-01-04""#),
            row("nodate", r#""requested":true,"since":"soon""#),
            row("theirs", old),
        ))
        .unwrap();
        let askers = BTreeMap::from([("theirs".to_string(), "agent")]);
        let now = fleet_base::clock::from_utc_iso("2026-01-05T00:00:00Z").unwrap();
        let got = aged(&board, &askers, "p q", now);
        let ids: Vec<(&str, i64, String)> = got
            .iter()
            .map(|a| (a.id.1.as_str(), a.hours, a.tags.join(" ")))
            .collect();
        assert_eq!(
            ids,
            [
                ("old", 96, "requested hold/x".to_string()),
                ("edge", 72, "requested".to_string())
            ]
        );
        assert!(aged(&board, &askers, "q", now).is_empty());
    }

    #[test]
    fn a_sighting_is_the_rows_own_and_a_live_item_links_its_row_and_takes() {
        let id = ("g".to_string(), "k-1".to_string());
        assert_eq!(first_seen("g\tk-10\t5\ng\tk-1\t7\n", &id), Some(7));
        assert_eq!(first_seen("h\tk-1\t7\n", &id), None);
        let items = [
            r#"{"state":"running","row":"g:k-1","takes":"g:k-2 h:k-3"}"#,
            r#"{"state":"done","row":"g:k-4"}"#,
        ];
        let items: Vec<Value> = items.into_iter().filter_map(json::parse).collect();
        let mut got: Vec<Id> = linked(&items).into_iter().collect();
        got.sort();
        let want = [("g", "k-1"), ("g", "k-2"), ("h", "k-3")];
        assert_eq!(got, want.map(|(p, k)| (p.to_string(), k.to_string())));
    }

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn ids(pairs: &[(&str, &str)]) -> HashSet<Id> {
        let own = |(p, k): &(&str, &str)| (p.to_string(), k.to_string());
        pairs.iter().map(own).collect()
    }

    #[test]
    fn a_row_stalls_once_unowned_for_the_whole_window_since_its_first_sighting() {
        let open = [
            v(r#"{"project":"g","key":"old"}"#),
            v(r#"{"project":"g","key":"young"}"#),
            v(r#"{"project":"g","key":"new"}"#),
            v(r#"{"project":"g","key":"taken"}"#),
            v(r#"{"project":"g"}"#),
        ];
        let before = "g\told\t6400\ng\tyoung\t6401\ng\ttaken\t1\ng\tgone\t1\n";
        let s = sight(&open, &ids(&[("g", "taken")]), before, 10_000, 60);
        let stalled: Vec<(&str, i64)> = s
            .stalled
            .iter()
            .map(|(r, age)| (field(r, "key"), *age))
            .collect();
        assert_eq!(stalled, [("old", 60)]);
        // A row with a live item, and one that left the walk, count again from their next sighting.
        assert_eq!(s.seen, "g\told\t6400\ng\tyoung\t6401\ng\tnew\t10000\n");
    }

    #[test]
    fn a_sprint_line_names_what_keeps_the_row_and_its_last_verdict() {
        let none = HashMap::new();
        let line = |row: &str, last| sprint_line(&v(row), 90, "PLAN", last);
        assert_eq!(
            line(r#"{"project":"g","key":"k"}"#, Some(&none)),
            "  k (g, 90 min); never judged"
        );
        assert_eq!(
            line(
                r#"{"project":"g","key":"k","uncommitted":1,"nobody":"tier 3","plan":true}"#,
                None
            ),
            "  k (g, uncommitted, 90 min); no worker takes it: tier 3; PLAN; last verdict unread"
        );
        // NEGATIVE CONTROL: a committed row that is no plan names neither.
        assert_eq!(
            line(
                r#"{"project":"g","key":"k","uncommitted":0,"plan":false}"#,
                Some(&none)
            ),
            "  k (g, 90 min); never judged"
        );
    }

    #[test]
    fn only_an_agents_row_of_an_open_sprint_with_nothing_to_wait_on_is_free_to_start() {
        let free = |more: &str| free_to_start(&v(&format!(r#"{{"owner":"agent"{more}}}"#)));
        assert!(free(r#","sprint":0"#));
        assert!(!free(""));
        assert!(!free(r#","sprint":1"#));
        assert!(!free(r#","sprint":0,"gate_wait":"waits on hold/x""#));
        assert!(!free(r#","sprint":0,"off":"the stage is off""#));
        assert!(!free_to_start(&v(r#"{"owner":"human","sprint":0}"#)));
    }

    #[test]
    fn a_row_is_held_on_purpose_by_an_open_gate_a_switch_or_a_hold_tag() {
        assert!(on_purpose(&v(r#"{"gate_wait":"waits on ask/a"}"#)));
        assert!(on_purpose(&v(r#"{"off":"project off"}"#)));
        assert!(on_purpose(&v(r#"{"gated":true,"gates":"hold/x"}"#)));
        // NEGATIVE CONTROL: a gate that cleared, and a hold tag no gate reads, hold nothing.
        assert!(!on_purpose(&v(r#"{"gated":true,"gates":"ask/a"}"#)));
        assert!(!on_purpose(&v(r#"{"gated":false,"gates":"hold/x"}"#)));
        assert!(!on_purpose(&v("{}")));
    }

    /// One gate clear, one pending and a hold, as `store gates` prints them.
    const GATES: &str =
        "\x1eask/ok\x1fclear\x1f\x1f\x1f\nask/open\x1fpending\x1f\x1f\x1f\nhold/x\x1fclear\x1f\x1f\x1f\n";

    fn aged_row(key: &str, tags: &[&str]) -> Aged {
        Aged {
            id: ("g".into(), key.into()),
            hours: 96,
            tags: tags.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn an_unlisted_row_is_a_stall_unless_its_own_gate_holds_it() {
        let gates = candidates::Gates::parse(GATES);
        let why = |tags: &[&str], project| unlisted_row(&aged_row("k", tags), &gates, project);
        assert_eq!(why(&["requested", "ask/open"], None), None);
        assert_eq!(why(&["hold/x"], None), None);
        let listed = "dispatch does not list it, though it lists its project";
        assert_eq!(why(&["requested", "ask/ok"], None).unwrap(), listed);
        // A tag no gate line names is no gate, so it holds nothing.
        assert_eq!(why(&["hold/unknown"], None).unwrap(), listed);
        assert_eq!(
            why(&[], Some("it is off")).unwrap(),
            "dispatch does not list project g: it is off"
        );
    }

    #[test]
    fn a_plan_row_says_why_inbox_plan_is_off_only_when_it_is() {
        let plain = "#plan, waits on inbox-plan";
        let said = |rc: i32, err: &str| {
            let s = fleet_base::test_util::calls::Script::new();
            s.on("agentctl enabled inbox-plan", rc, "", err);
            plan_wait()
        };
        assert_eq!(said(0, "warned"), plain);
        assert_eq!(said(2, "no such runner"), plain);
        assert_eq!(said(1, "off; by me\n"), format!("{plain}, but off, by me"));
    }

    #[test]
    fn a_listed_row_reads_its_plan_runner_once_and_only_for_a_plan_row() {
        let s = fleet_base::test_util::calls::Script::new();
        s.on("agentctl enabled inbox-plan", 0, "", "");
        let plan = std::cell::OnceCell::new();
        let why = |row: &str| listed_row(&v(row), &plan);
        assert_eq!(why("{}"), "listed and runnable, no pass started it");
        assert_eq!(
            why(r#"{"nobody":"tier 3","plan":true}"#),
            "no worker takes it: tier 3"
        );
        assert_eq!(s.count("agentctl"), 0);
        assert_eq!(why(r#"{"plan":true}"#), "#plan, waits on inbox-plan");
        assert_eq!(why(r#"{"plan":true}"#), "#plan, waits on inbox-plan");
        assert_eq!(s.count("agentctl"), 1);
    }

    #[test]
    fn a_requested_row_queued_held_on_purpose_or_on_an_off_project_is_no_stall() {
        let d = fleet_base::test_util::Scratch::new("stalled-requested");
        let s = fleet_base::test_util::calls::Script::new();
        s.env("VERDICTS", &d.join("none.jsonl").to_string_lossy())
            .env("DISPATCH_OFF_PROJECTS", "off other");
        let reads = Reads {
            items: Vec::new(),
            linked: ids(&[("g", "queued")]),
            board_text: String::new(),
            board: Value::Null,
            gates: candidates::Gates::parse(GATES),
        };
        let mut rows: Vec<Aged> = ["free", "queued", "gated", "nobody"]
            .iter()
            .map(|k| aged_row(k, &[]))
            .collect();
        rows.push(Aged {
            id: ("off".into(), "switched".into()),
            hours: 96,
            tags: Vec::new(),
        });
        let listed = [
            r#"{"project":"g","key":"free"}"#,
            r#"{"project":"g","key":"queued"}"#,
            r#"{"project":"g","key":"gated","gate_wait":"waits on ask/a"}"#,
            r#"{"project":"g","key":"nobody","nobody":"tier 3"}"#,
            r#"{"project":"off","key":"switched"}"#,
        ];
        let found = requested_lines(&rows, &reads, listed.map(v).into()).unwrap();
        let lines: Vec<&str> = found.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            lines,
            [
                "  free (g, 96h): listed and runnable, no pass started it; never judged",
                "  nobody (g, 96h): no worker takes it: tier 3; never judged",
            ]
        );
    }

    #[test]
    fn a_hold_someone_set_trips_neither_read_and_forgets_the_sprint_sightings() {
        let d = fleet_base::test_util::Scratch::new("stalled-paused");
        let seen = d.join("sprint-stalled.tsv");
        std::fs::write(&seen, "g\tk\t1\n").unwrap();
        let s = fleet_base::test_util::calls::Script::new();
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        );
        s.env("AGENT_FACTORY_DIR", fixture).on(
            "agent-hold check",
            1,
            "held: dispatch since 1 by me: load",
            "",
        );
        assert_eq!(sprint_stalled(&d.0, ""), Ok(0));
        assert!(!seen.exists());
        assert_eq!(requested_stalled("", ""), Ok(0));
        // Nothing past the hold was read.
        assert_eq!(s.count("agent-queue") + s.count("notes"), 0);
    }

    #[test]
    fn a_stalled_read_that_cannot_answer_is_unreadable_and_never_all_clear() {
        let d = fleet_base::test_util::Scratch::new("stalled-reads");
        let workers = d.join("workers.json");
        let board = r#"{"rows":[]}"#;
        let why = |gates: &str, list: i32, board: &str| {
            let s = fleet_base::test_util::calls::Script::new();
            s.env("GATES_FAILED", gates)
                .env("DISPATCH_WORKERS", &workers.to_string_lossy())
                .on("agent-queue list --json", list, "", "")
                .ok("notes board --json --waiting", board);
            reads("").err().unwrap_or_default()
        };
        assert_eq!(why("gates: locked", 0, board), "gates: locked");
        assert_eq!(why("", 1, board), "agent-queue list --json failed");
        let unread = "notes board --json failed or has no rows";
        assert_eq!(why("", 0, "{}"), unread);
        std::fs::write(&workers, "{}").unwrap();
        assert!(why("", 0, board).starts_with("no workers in "));
        // NEGATIVE CONTROL: with a worker, every read answers.
        std::fs::write(&workers, r#"{"w":{"max_tier":3}}"#).unwrap();
        assert_eq!(why("", 0, board), "");
        assert_eq!(answer(Err("x".into())), Ok(2));
        assert_eq!(answer(Ok(1)), Ok(1));
    }
}
