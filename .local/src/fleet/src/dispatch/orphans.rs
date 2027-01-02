//! The orphan sweep of reap (plan P280): a board row started that no queue item owns. Its session never
//! filed an item, or its item ended with the row left started. A row whose work merged closes by that
//! PR (land_orphan), one whose item or promote says how it ended, or whose item works another row, is
//! settled past a grace (orphan_settle), and the rest go back unstarted at the timer.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table); a stuck row prints as
//! closers::tell prints it (stuck.rs reap_stuck):
//! unstart-orphans --grace S --orphan-hours H --row-hours H   what it settled, a line each (lib/settle.sh unstart_orphans)

use super::closers::{self, lane_of, started, tell, BoardRow};
use super::op::{int, Ops};
use super::sys::{self, TOOL};
use super::{key_text, verbs};
use crate::child::Opt;
use crate::links_rules::{gated_rows, row_key, row_owned};
use agent_core::{files, paths};
use fleet_base::call::{emit, say};
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::HashMap;

pub(crate) const OPS: &Ops = &[(
    "unstart-orphans",
    &["--grace", "--orphan-hours", "--row-hours"],
    0,
    |c| {
        let limits = Limits {
            grace: int(c, "--grace")?,
            orphan_hours: int(c, "--orphan-hours")?,
            row_hours: int(c, "--row-hours")?,
        };
        unstart_orphans(&limits);
        Ok(0)
    },
)];

/// How long a row is seen orphaned before each settling: `grace` seconds before what its item or
/// promote says of it (a session files its item a moment after it starts the row), `row_hours`
/// before the timer. `orphan_hours` is how far back a landed item is looked for, plus a day.
pub(super) struct Limits {
    pub(super) grace: i64,
    pub(super) orphan_hours: i64,
    pub(super) row_hours: i64,
}

/// What an item's PR says of its row.
#[derive(Debug, PartialEq)]
enum Land {
    /// The PR holds the row: open, or merged, and what the close did was printed.
    Held,
    /// No PR holds it: none, closed unmerged, or one its forge says does not exist.
    No,
    Unread,
}

/// land_orphan: a started row whose item ended ok before its PR merged goes by that PR, not by the
/// timer. An OPEN PR leaves the row started for the merge. `open` is land_row's call: the row may be
/// unstarted, and an open PR holds it only for an item that landed, since a failed or cancelled run's
/// PR left open is nobody's and must not keep a held row from its ask.
fn land_orphan(slug: &str, it: &Value, open: bool) -> Land {
    let mut it = it.clone();
    if key_text(&it, "merged").is_empty() {
        let pr = key_text(&it, "pr");
        if pr.is_empty() {
            return Land::No;
        }
        match closers::merge_state(slug, &it) {
            Err(3) => {
                say(
                    TOOL,
                    &format!(
                        "land_orphan: {slug}: the forge has no PR {pr}, so no PR holds its row"
                    ),
                );
                return Land::No;
            }
            Err(_) => return Land::Unread,
            Ok((state, _)) if state == "OPEN" => {
                return match open && key_text(&it, "outcome") != "landed" {
                    true => Land::No,
                    false => Land::Held,
                };
            }
            Ok((state, oid))
                if state == "MERGED"
                    && !oid.is_empty()
                    && closers::record_merged(slug, &it, &oid) =>
            {
                it.put("merged", Value::Str(oid));
            }
            Ok(_) => return Land::No,
        }
    }
    tell(slug, &it, closers::close_row(slug, &it, open));
    Land::Held
}

/// land_row: each done item naming the row with a PR, newest first, goes to land_orphan with its own
/// record, so a later run under the same slug (the queue shows the newest) does not hide the one that
/// landed (ar-225 and ar-3634, 2026-11-22). A partial landing is not the row's work (ar-1270).
pub(super) fn land_row(done: Vec<Value>, row: &str) -> i32 {
    for it in row_items(done, row) {
        match land_orphan(&key_text(&it, "slug"), &it, true) {
            Land::Held => return 0,
            Land::Unread => return 2,
            Land::No => (),
        }
    }
    1
}

/// The items that may have landed the row whole, newest first.
fn row_items(items: Vec<Value>, row: &str) -> Vec<Value> {
    let named = items.into_iter().filter(|it| {
        key_text(it, "row") == row
            && !key_text(it, "pr").is_empty()
            && key_text(it, "partial") != "yes"
    });
    let mut named = by_finished(named.collect());
    named.reverse();
    named
}

fn by_finished(items: Vec<Value>) -> Vec<Value> {
    json::sort_by(items, |it| Value::Str(key_text(it, "finished")))
}

/// promote_cut: the row's promote stopped between its two writes. Since the row was last open,
/// fleet-dispatch started it and no item, promote or land event followed. A pass killed there
/// (ar-8018, 2026-12-07) leaves a row nothing else hands back before the timer (ar-6517). A requeued
/// item's start has its item events beside it, so it is no cut; a record that does not read is no proof.
fn promote_cut(ingest: &str, project: &str, id: &str) -> bool {
    let named = format!("\"id\":\"{id}\"");
    let read: Option<Vec<Value>> = ingest
        .lines()
        .filter(|l| l.contains(&named))
        .map(json::parse)
        .collect();
    let mut events = read.unwrap_or_default();
    events.retain(|e| key_text(e, "from") == project);
    let is = |e: &Value, key: &str, any: &[&str]| any.contains(&key_text(e, key).as_str());
    let opened = ["added", "filed", "unstarted", "reopened"];
    let since = events
        .iter()
        .rposition(|e| is(e, "action", &opened))
        .map_or(0, |at| at + 1);
    let after = &events[since..];
    after.iter().any(|e| {
        is(e, "action", &["started"]) && is(e, "by", &[TOOL]) && is(e, "stage", &["backlog"])
    }) && !after
        .iter()
        .any(|e| is(e, "stage", &["queue", "promote", "land"]))
}

/// orphan_settle: an agent orphan seen past the grace, settled before the timer; false leaves it to
/// the timer. A row whose newest item closed ok with no PR lost the close its move wrote, so it closes
/// on that item (agent-queue reclose). A second story row is dropped (second_story). A row whose promote was cut owns no item and never will: it is
/// un-started with no failed verdict, since the pass that died failed, not the row.
fn orphan_settle(row: &BoardRow, story: &str, done: &[Value]) -> bool {
    let ingest = paths::home_state_dir("DISPATCH_NOTES_INGEST", "notes/ingest.jsonl");
    orphan_settle_by(row, story, done, &ingest)
}

/// orphan_settle with the notes ingest record it reads a cut promote from.
fn orphan_settle_by(row: &BoardRow, story: &str, done: &[Value], ingest: &std::path::Path) -> bool {
    let (p, id) = (&row.project, &row.key);
    let closed = sys::queue_read(&["reclose", &format!("{p}:{id}")]);
    if closed.ok() {
        let at = format!(" board row {id} ");
        let how = closed.out.split_once(&at).map_or(&*closed.out, |(_, h)| h);
        let first = closed.out.lines().next().unwrap_or("");
        sys::logline(&format!(
            "settled orphan {p} agent row {id}: its item closed ok with no PR ({first})"
        ));
        row.event(&format!("orphan row settled on its item: {how}"), "", &[]);
        emit(format!("settled {p}: {id} ({how})"));
        return true;
    }
    if second_story(row, story, done) {
        return true;
    }
    let ingest = std::fs::read_to_string(ingest).unwrap_or_default();
    if !promote_cut(&ingest, p, id) {
        return orphan_item_ended(&crate::dispatch_conf::verdicts_file(), row, done);
    }
    if !closers::notes(row, &["unstart", id], &Opt::silent()).ok() {
        sys::logline(&format!(
            "orphan {p} agent row {id}: its promote was cut, un-start failed"
        ));
        return false;
    }
    let why = "its promote stopped before it filed an item";
    sys::logline(&format!("un-started orphan {p} agent row {id}: {why}"));
    row.event(&format!("orphan row un-started: {why}"), "", &[]);
    emit(format!("un-started {p}: {id} ({why})"));
    true
}

/// second_story: the row is the story row of item `story`, which works another row, so it is a second copy
/// and is dropped, as inbox-triage's link_item drops one it files for such an item. That check reads its own
/// host's copy of the item: when two hosts each give the item a row, the store merge keeps one and the other
/// stays started with no owner (ar-13509). False when a done item names this row (its own work, not a
/// copy), when the item does not read, has no row or is on this one, or when the drop failed.
fn second_story(row: &BoardRow, story: &str, done: &[Value]) -> bool {
    let (p, id) = (&row.project, &row.key);
    // The id alone, in any case: a row that moved boards keeps its id.
    let is_here = |at: &str| {
        at.split_once(':')
            .is_some_and(|(_, k)| k.eq_ignore_ascii_case(id))
    };
    if story.is_empty() || done.iter().any(|it| is_here(&key_text(it, "row"))) {
        return false;
    }
    let had = sys::show(story)
        .map(|it| key_text(&it, "row"))
        .unwrap_or_default();
    let named = had.split_once(':').is_some_and(|(_, k)| !k.is_empty());
    if !named || is_here(&had) {
        return false;
    }
    let why = format!("a second story row of item {story}, which works {had}");
    if !closers::notes(row, &["drop", "--why", &why, "--", id], &Opt::silent()).ok() {
        sys::logline(&format!("orphan {p} agent row {id}: {why}; drop failed"));
        return false;
    }
    sys::logline(&format!("dropped orphan {p} agent row {id}: {why}"));
    row.event(&format!("orphan row dropped: {why}"), story, &[]);
    emit(format!("dropped {p}: {id} ({why})"));
    true
}

/// The item a row was filed as the story of: its last `item: <slug>` detail, empty with none.
fn story_of(row: &Value) -> String {
    let details = row.at("details").items().iter().rev().map(Value::text);
    let mut slugs = details.filter_map(|d| Some(d.strip_prefix("item: ")?.trim().to_string()));
    slugs.next().unwrap_or_default()
}

/// orphan_item_ended: the row's newest failed or cancelled item was settled now, as settle_row would
/// have. reap_done_rows reads only today's and yesterday's items, so one that ended before then was
/// never settled and its row waited the whole timer (ar-8775). False when no such item exists, when
/// its failure is on record already (charging it twice would hold the row early) or the record does not
/// read (said), or when the row is still started.
fn orphan_item_ended(log: &std::path::Path, row: &BoardRow, done: &[Value]) -> bool {
    let Some(slug) = ended_item(done, &format!("{}:{}", row.project, row.key)) else {
        return false;
    };
    match charged(log, &slug) {
        Ok(false) => (),
        Ok(true) => return false,
        Err(why) => {
            say(TOOL, &format!("orphan_item_ended: {slug}: {why}"));
            return false;
        }
    }
    if let Some(it) = sys::show(&slug) {
        tell(&slug, &it, closers::settle_row(&slug, &it));
    }
    !started(&row.line())
}

/// Whether the verdicts log at `file` holds the failure item `slug`'s own end wrote.
fn charged(file: &std::path::Path, slug: &str) -> Result<bool, String> {
    let end = format!("\"reason\":\"queue item {slug} ended");
    Ok(crate::dispatch_conf::verdicts_read_raw(file)?.contains(&end))
}

/// The newest agent item of the row that ended not ok, `done` oldest first.
fn ended_item(done: &[Value], row: &str) -> Option<String> {
    let newest = done.iter().rfind(|it| {
        key_text(it, "row") == row && lane_of(it) == "agent" && key_text(it, "status") != "ok"
    });
    let slug = key_text(newest?, "slug");
    (!slug.is_empty()).then_some(slug)
}

/// The items that landed, by the lane and row (`<project>:<key>`) each names, the newest winning:
/// `done` is oldest first.
fn landed(done: &[Value]) -> HashMap<(String, String), String> {
    done.iter()
        .filter(|it| key_text(it, "outcome") == "landed" && !key_text(it, "row").is_empty())
        .map(|it| ((lane_of(it), key_text(it, "row")), key_text(it, "slug")))
        .collect()
}

/// The started rows no owner holds that are the fleet's to settle. A human row is only while its marker
/// carries the `run:` the queue writes when its item runs (unstart and done take it off): the human
/// flips their own `[/]` in nvim with none. No human row of a profile with automation off is. Each comes
/// with its story item (story_of).
fn orphans(board: &Value, owners: &[Value]) -> Vec<(BoardRow, String)> {
    let (marker, ran) = (Ere::new("<!--([^>]*)-->"), Ere::new("[[:space:]]run:[0-9]"));
    let ours = |r: &Value| match key_text(r, "owner").as_str() {
        "agent" => true,
        "human" => {
            let mark = marker.group(&key_text(r, "raw"), 1);
            r.at("automation") != &Value::Bool(false) && ran.is_match(&format!(" {mark}"))
        }
        _ => false,
    };
    board
        .at("rows")
        .items()
        .iter()
        .filter(|r| key_text(r, "state") == "doing" && ours(r) && !row_owned(r, owners))
        .map(|r| {
            let project = key_text(r, "project");
            let row = BoardRow {
                key: row_key(r)[project.len() + 1..].to_string(),
                profile: key_text(r, "profile"),
                lane: key_text(r, "owner"),
                project,
            };
            (row, story_of(r))
        })
        .collect()
}

/// A row's line in orphans.tsv but for its first sighting: `<profile or ->`, project and key, then
/// `human` after the time for a human row (an agent row's line has four columns).
fn sighting(row: &BoardRow, first: i64) -> String {
    let profile = match row.profile.as_str() {
        "" => "-",
        p => p,
    };
    let tag = if row.lane == "human" { "\thuman" } else { "" };
    format!("{profile}\t{}\t{}\t{first}{tag}\n", row.project, row.key)
}

/// When the row was first seen orphaned, by the sightings of the passes before this one.
fn first_seen(seen: &str, row: &BoardRow) -> Option<i64> {
    seen.lines().find_map(|l| {
        let first = l.split('\t').nth(3)?.parse().ok()?;
        (sighting(row, first).trim_end() == l).then_some(first)
    })
}

/// unstart_orphans: settle each started row that no active item or gated row owns (row_owned: its row,
/// its takes, or its plan's live chain). An item that landed in the last `orphan_hours` plus a day
/// decides by its PR first; then what its item or promote says, past the grace; then the timer:
/// un-started with a failed verdict, so the row is judged again. A row that stops being an orphan drops
/// out of orphans.tsv. A queue or board that does not read changes nothing. The board feed covers
/// every profile, as the KPI does.
pub(super) fn unstart_orphans(limits: &Limits) {
    if verbs::held("land") {
        return;
    }
    let Some(board) = sys::board(&[]) else {
        return;
    };
    let since = clock::day_of(clock::today_num() - limits.orphan_hours / 24 - 1);
    let done = ["list", "--json", "--state", "done", "--since", &since];
    let active = sys::queue_items(&["list", "--json"]);
    let (Some(mut owners), Some(done), Value::Arr(_)) =
        (active, sys::queue_items(&done), board.at("rows"))
    else {
        return;
    };
    owners.extend(gated_rows(&board, crate::planlinks::BOARD_GATED_RE));
    let done = by_finished(done);
    let landed = landed(&done);
    let file = sys::dir().join("orphans.tsv");
    // unmovable and unreadable: no row's clock is known, so none times out and the file stays
    let (before, kept) = match crate::store::read_or_set_aside(&file) {
        Some(t) => (t, true),
        None => (String::new(), false),
    };
    let (now, mut seen) = (clock::now(), String::new());
    for (row, story) in orphans(&board, &owners) {
        let id = (row.lane.clone(), format!("{}:{}", row.project, row.key));
        let item = landed
            .get(&id)
            .and_then(|slug| Some((slug, sys::show(slug)?)));
        if item.is_some_and(|(slug, it)| land_orphan(slug, &it, false) == Land::Held) {
            continue;
        }
        let first = first_seen(&before, &row).unwrap_or(now);
        let age = now - first;
        if row.lane == "agent" && age >= limits.grace && orphan_settle(&row, &story, &done) {
            continue;
        }
        if age < limits.row_hours * 3600 {
            seen += &sighting(&row, first);
        } else if kept {
            time_out(&row, limits.row_hours);
        }
    }
    if !kept {
        return;
    }
    let wrote = std::fs::create_dir_all(sys::dir()).and_then(|()| files::replace(&file, &seen));
    if let Err(e) = wrote {
        say(TOOL, &format!("unstart_orphans: {}: {e}", file.display()));
    }
}

/// A row orphaned for the whole timer: un-started, and the failed verdict the judge reads.
fn time_out(row: &BoardRow, hours: i64) {
    let BoardRow {
        project: p,
        lane,
        key,
        ..
    } = row;
    if !closers::notes(row, &["unstart", key], &Opt::silent()).ok() {
        sys::logline(&format!("orphan {p} {lane} row {key}: un-start failed"));
        return;
    }
    closers::record_failed(row, &format!("started {hours}h with no queue item"));
    sys::logline(&format!(
        "un-started orphan {p} {lane} row (started {hours}h with no queue item): {key}"
    ));
    let what = format!("orphan row un-started: {hours}h with no queue item");
    row.event(&what, "", &[]);
    emit(format!(
        "un-started {p}: {key} (started with no queue item)"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};

    fn all(text: &str) -> Vec<Value> {
        json::values(text)
    }

    #[test]
    fn a_cut_promote_is_a_start_with_no_item_event_after_the_row_was_last_open() {
        let e = |action: &str, stage: &str, by: &str| {
            format!(
                r#"{{"from":"p","id":"ar-1","action":"{action}","stage":"{stage}","by":"{by}"}}"#
            ) + "\n"
        };
        let start = e("started", "backlog", TOOL);
        assert!(promote_cut(&start, "p", "ar-1"));
        assert!(promote_cut(
            &(e("queued", "queue", "x") + &e("unstarted", "backlog", "x") + &start),
            "p",
            "ar-1"
        ));
        assert!(!promote_cut(
            &(start.clone() + &e("queued", "queue", "x")),
            "p",
            "ar-1"
        ));
        assert!(!promote_cut(&e("started", "backlog", "human"), "p", "ar-1"));
        assert!(!promote_cut(
            &(start.clone() + &e("filed", "backlog", "x")),
            "p",
            "ar-1"
        ));
        assert!(!promote_cut(&start, "q", "ar-1"));
        assert!(!promote_cut(&start, "p", "ar-2"));
        assert!(!promote_cut(
            &(start + "{\"id\":\"ar-1\" cut\n"),
            "p",
            "ar-1"
        ));
        assert!(!promote_cut("", "p", "ar-1"));
    }

    #[test]
    fn the_newest_whole_landing_of_a_row_is_tried_first() {
        let items = all(
            r#"{"slug":"old","row":"p:1","pr":"o/r#1","finished":"2026-01-01"}
               {"slug":"new","row":"p:1","pr":"o/r#2","finished":"2026-01-02"}
               {"slug":"part","row":"p:1","pr":"o/r#3","partial":"yes","finished":"2026-01-03"}
               {"slug":"bare","row":"p:1","finished":"2026-01-04"}
               {"slug":"other","row":"p:2","pr":"o/r#4","finished":"2026-01-05"}"#,
        );
        let slugs: Vec<_> = row_items(items, "p:1")
            .iter()
            .map(|i| key_text(i, "slug"))
            .collect();
        assert_eq!(slugs, ["new", "old"]);
    }

    #[test]
    fn an_ended_item_is_the_newest_agent_one_that_is_not_ok() {
        let done = all(
            r#"{"slug":"a","row":"p:1","status":"failed","finished":"2026-01-01"}
               {"slug":"b","row":"p:1","status":"cancelled","finished":"2026-01-02"}
               {"slug":"c","row":"p:1","status":"ok","finished":"2026-01-03"}
               {"slug":"d","row":"p:1","owner":"human","status":"failed","finished":"2026-01-04"}"#,
        );
        assert_eq!(ended_item(&done, "p:1").as_deref(), Some("b"));
        assert_eq!(ended_item(&done, "p:2"), None);
        assert_eq!(ended_item(&done[2..3], "p:1"), None);
    }

    #[test]
    fn an_items_end_is_charged_by_its_line_and_a_log_that_does_not_read_says_neither() {
        let d = Scratch::new("orphan-charged");
        let file = d.join("verdicts.jsonl");
        assert_eq!(charged(&file, "a"), Ok(false));
        write(&file, "{\"reason\":\"queue item a ended failed\"}\n");
        assert_eq!(charged(&file, "a"), Ok(true));
        assert_eq!(charged(&file, "b"), Ok(false));
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(charged(&file, "a").is_err());
    }

    #[test]
    fn only_a_started_unowned_row_the_fleet_runs_is_an_orphan() {
        let board = json::parse(
            r#"{"rows":[
            {"project":"p","owner":"agent","state":"doing","id":"a-1","text":"x","details":["item: s-1"]},
            {"project":"p","owner":"agent","state":"open","id":"a-2","text":"x"},
            {"project":"p","owner":"agent","state":"doing","id":"a-3","text":"fix(core): slots #tier/3 #size/m"},
            {"project":"p","owner":"agent","state":"doing","id":null,"text":"plan pp","details":["Run the open phases of the approved plan /plans/pp.md in order"]},
            {"project":"p","owner":"agent","state":"doing","text":"Legacy Fix","profile":"bnb"},
            {"project":"p","owner":"human","state":"doing","id":"h-1","raw":"- [/] x <!-- id:h-1 run:1700 -->"},
            {"project":"p","owner":"human","state":"doing","id":"h-2","raw":"- [/] run:1 x <!-- id:h-2 -->"},
            {"project":"p","owner":"human","state":"doing","id":"h-3"},
            {"project":"p","owner":"human","state":"doing","id":"h-4","automation":false,"raw":"- [/] x <!-- run:1700 -->"},
            {"project":"p","owner":"human","state":"doing","id":"h-5","raw":"- [/] x <!-- id:h-5 run:1700 -->"}]}"#,
        )
        .unwrap();
        let owners = all(
            r#"{"slug":"s","row":"p:a-3"}{"slug":"pp-p1","plan":"/plans/pp.md"}{"slug":"h","owner":"human","row":"p:h-5"}"#,
        );
        let rows = orphans(&board, &owners);
        let keys: Vec<_> = rows
            .iter()
            .map(|(r, _)| (r.profile.as_str(), r.key.as_str()))
            .collect();
        assert_eq!(keys, [("", "a-1"), ("bnb", "legacy fix"), ("", "h-1")]);
        let stories: Vec<_> = rows.iter().map(|(_, story)| story.as_str()).collect();
        assert_eq!(stories, ["s-1", "", ""]);
        // NEGATIVE CONTROL: with no live item, the rows they held are orphans too.
        assert_eq!(orphans(&board, &[]).len(), 6);
    }

    #[test]
    fn a_sighting_is_read_back_for_its_own_lane_and_profile() {
        let row = |profile: &str, lane: &str| BoardRow {
            profile: profile.into(),
            project: "p".into(),
            lane: lane.into(),
            key: "k-1".into(),
        };
        let seen = "-\tp\tk-1\t100\nbnb\tp\tk-1\t200\n-\tp\tk-1\t300\thuman\n";
        assert_eq!(first_seen(seen, &row("", "agent")), Some(100));
        assert_eq!(first_seen(seen, &row("bnb", "agent")), Some(200));
        assert_eq!(first_seen(seen, &row("", "human")), Some(300));
        assert_eq!(first_seen(seen, &row("bnb", "human")), None);
        assert_eq!(sighting(&row("", "human"), 300), "-\tp\tk-1\t300\thuman\n");
    }

    #[test]
    fn the_newest_landed_item_names_the_row() {
        let done = all(
            r#"{"slug":"a","row":"p:1","outcome":"landed","finished":"2026-01-01"}
               {"slug":"b","row":"p:1","outcome":"landed","finished":"2026-01-02"}
               {"slug":"h","row":"p:1","owner":"human","outcome":"landed","finished":"2026-01-03"}
               {"slug":"f","row":"p:2","outcome":"failed","finished":"2026-01-03"}"#,
        );
        let landed = landed(&done);
        assert_eq!(landed[&("agent".to_string(), "p:1".to_string())], "b");
        assert_eq!(landed[&("human".to_string(), "p:1".to_string())], "h");
        assert_eq!(landed.len(), 2);
    }

    /// land_orphan's verdict for a done item on `o/r#4`, with no PR of it read open, whose forge view exits `rc` and reads `line`.
    fn verdict(s: &Script, rc: i32, line: &str, more: &str) -> Land {
        s.ok("agent-core forge dir", "/tmp")
            .on("agent-core forge view", rc, "{}", "")
            .ok("agent-core pr-ci line", line)
            .ok("agent-queue show t", "{}")
            .ok("agent-queue set t", "")
            .ok("agent-hold", "")
            .ok("logger", "");
        let it = format!(r#"{{"slug":"t","pr":"o/r#4"{more}}}"#);
        land_orphan("t", &json::parse(&it).unwrap(), false)
    }

    #[test]
    fn a_merge_read_for_an_orphan_is_recorded_once_and_a_recorded_one_reads_no_forge() {
        let s = Script::new();
        assert_eq!(verdict(&s, 0, "MERGED abc1234", ""), Land::Held);
        assert_eq!(s.count("agent-queue set t merged=abc1234"), 1);
        drop(s);
        let s = Script::new();
        let more = r#","merged":"abc1234""#;
        assert_eq!(verdict(&s, 1, "", more), Land::Held);
        assert_eq!(s.count("forge view"), 0, "{:?}", s.log());
        assert_eq!(s.count("agent-queue set"), 0);
    }

    #[test]
    fn an_orphan_closes_on_its_item_and_a_cut_promote_goes_back_to_the_board() {
        let row = BoardRow {
            project: "p".into(),
            key: "ar-1".into(),
            lane: "agent".into(),
            profile: String::new(),
        };
        let scratch = Scratch::new("orphan-settle");
        let ingest = scratch.0.join("ingest.jsonl");
        write(
            &ingest,
            &format!(
                r#"{{"from":"p","id":"ar-1","action":"started","stage":"backlog","by":"{TOOL}"}}"#
            ),
        );
        let settle = |s: &Script, rc| {
            s.on("agent-queue reclose p:ar-1", rc, "", "")
                .ok("logger", "")
                .ok("notes", "");
            orphan_settle_by(&row, "", &[], &ingest)
        };
        let s = Script::new();
        assert!(settle(&s, 0));
        assert_eq!(s.count("unstart"), 0, "{:?}", s.log());
        drop(s);
        let s = Script::new();
        assert!(settle(&s, 1));
        assert_eq!(s.count("unstart ar-1"), 1, "{:?}", s.log());
        drop(s);
        // A second story row is dropped, not un-started, cut promote or not.
        let s = Script::new();
        s.on("agent-queue reclose p:ar-1", 1, "", "")
            .ok("agent-queue show pr-7", r#"{"slug":"pr-7","row":"p:ar-2"}"#)
            .ok("logger", "")
            .ok("notes", "");
        assert!(orphan_settle_by(&row, "pr-7", &[], &ingest));
        assert_eq!((s.count("drop --why"), s.count("unstart")), (1, 0));
        drop(s);
        // NEGATIVE CONTROL: with no cut promote and no ended item, the row waits for its timer
        write(&ingest, "");
        let s = Script::new();
        assert!(!settle(&s, 1));
        assert_eq!(s.count("unstart"), 0, "{:?}", s.log());
    }

    #[test]
    fn a_story_row_whose_item_works_another_row_is_dropped() {
        let row = BoardRow {
            project: "p".into(),
            key: "ar-1".into(),
            lane: "agent".into(),
            profile: String::new(),
        };
        // (what second_story said, the drops it made) for an item that shows as `item`.
        let run = |story: &str, show: (i32, &str), done: &str| {
            let s = Script::new();
            s.on("agent-queue show pr-7", show.0, show.1, "")
                .ok("logger", "")
                .ok("notes", "");
            let dropped = second_story(&row, story, &all(done));
            (dropped, s.count("drop --why"))
        };
        let other = (0, r#"{"slug":"pr-7","row":"p:ar-2"}"#);
        assert_eq!(run("pr-7", other, ""), (true, 1));
        // NEGATIVE CONTROL: no story item, one that does not read, has no row or is on this row (its board
        // renamed included), and a row a done item worked are each left to the other rules.
        assert_eq!(run("", other, ""), (false, 0));
        assert_eq!(run("pr-7", (1, ""), ""), (false, 0));
        assert_eq!(run("pr-7", (0, r#"{"slug":"pr-7"}"#), ""), (false, 0));
        for on in ["p:ar-1", "q:AR-1"] {
            let item = format!(r#"{{"slug":"pr-7","row":"{on}"}}"#);
            assert_eq!(run("pr-7", (0, &item), ""), (false, 0), "{on}");
        }
        for on in ["p:ar-1", "q:AR-1"] {
            let done = format!(r#"{{"slug":"old","row":"{on}"}}"#);
            assert_eq!(run("pr-7", other, &done), (false, 0), "{on}");
        }
    }

    #[test]
    fn a_rows_story_is_its_last_item_detail() {
        let of = |row: &str| story_of(&json::parse(row).unwrap());
        assert_eq!(
            of(r#"{"details":["PR o/r#7","item: old","item: pr-7","goal: item: x"]}"#),
            "pr-7"
        );
        assert_eq!(of(r#"{"details":["see item: pr-7"]}"#), "");
        assert_eq!(of("{}"), "");
    }

    #[test]
    fn an_open_pr_holds_its_row_and_a_closed_or_missing_one_does_not() {
        let land = |view: i32, line: &str, outcome: &str, open: bool| {
            let s = fleet_base::test_util::calls::Script::new();
            s.on("agent-core forge view", view, "{}", "")
                .ok("agent-core forge dir", "")
                .ok("agent-core pr-ci line", line);
            let it = json::parse(&format!(
                r#"{{"slug":"fix","project":"p","row":"p:a-1","pr":"o/r#12","outcome":"{outcome}"}}"#
            ))
            .unwrap();
            land_orphan("fix", &it, open)
        };
        assert_eq!(land(0, "OPEN -\n", "landed", false), Land::Held);
        assert_eq!(land(0, "OPEN -\n", "landed", true), Land::Held);
        // A failed run's PR left open is nobody's.
        assert_eq!(land(0, "OPEN -\n", "failed", true), Land::No);
        // NEGATIVE CONTROL: closed unmerged or unknown to its forge holds nothing, and a forge that does not
        // answer decides nothing.
        assert_eq!(land(0, "CLOSED -\n", "landed", false), Land::No);
        assert_eq!(land(3, "", "landed", false), Land::No);
        assert_eq!(land(1, "", "landed", false), Land::Unread);
    }

    #[test]
    fn a_rows_landing_stops_at_the_item_that_holds_it_or_cannot_be_read() {
        let two = r#"{"slug":"a","project":"p","row":"p:a-1","pr":"o/r#1","outcome":"landed","finished":"2026-01-01"}
                     {"slug":"b","project":"p","row":"p:a-1","pr":"o/r#2","outcome":"landed","finished":"2026-01-02"}"#;
        let land = |view: i32, line: &str| {
            let s = Script::new();
            s.on("agent-core forge view", view, "{}", "")
                .ok("agent-core forge dir", "")
                .ok("agent-core pr-ci line", line);
            (land_row(all(two), "p:a-1"), s.count("forge view"))
        };
        assert_eq!(land(0, "OPEN -\n"), (0, 1));
        assert_eq!(land(1, ""), (2, 1));
        // NEGATIVE CONTROL: a PR closed unmerged holds nothing, so the older item is asked too, and none landed it
        assert_eq!(land(0, "CLOSED -\n"), (1, 2));
        assert_eq!(land_row(all(two), "p:a-2"), 1);
    }

    #[test]
    fn a_row_whose_item_ended_is_settled_unless_it_still_reads_started() {
        let d = Scratch::new("orphan-ended");
        let row = BoardRow {
            profile: String::new(),
            project: "p".into(),
            lane: "agent".into(),
            key: "a-1".into(),
        };
        let done = all(r#"{"slug":"a","row":"p:a-1","status":"failed"}"#);
        let ended = |log: &str, line: &str| {
            let file = d.join("verdicts.jsonl");
            write(&file, log);
            let s = Script::new();
            s.ok("agent-queue show a", "{}")
                .ok("agent-hold", "")
                .ok("list --all", &format!("a\tb\ta-1\t{line} fix it"));
            (
                orphan_item_ended(&file, &row, &done),
                s.count("agent-queue show"),
            )
        };
        assert_eq!(ended("", "- [ ]"), (true, 1));
        assert_eq!(ended("", "- [/]"), (false, 1));
        // An end already charged is settled once: a second charge would fail the row twice for one run.
        let charged = "{\"reason\":\"queue item a ended failed\"}\n";
        assert_eq!(ended(charged, "- [ ]"), (false, 0));
        // NEGATIVE CONTROL: no ended item, and nothing is read
        let _none = Script::new();
        assert!(!orphan_item_ended(&d.join("verdicts.jsonl"), &row, &[]));
    }
}
