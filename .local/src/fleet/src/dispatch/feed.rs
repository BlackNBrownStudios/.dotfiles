//! The board as promote reads it: the shared feed, one row of it, a row's raw line by its key, whose
//! words its `#requested` is, and the candidates snapshot a promoted row leaves.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! promote-feed                                 `notes board --json --waiting`, a copy reused DISPATCH_FEED_TTL seconds; exit 1 when notes failed (row-facts.sh)
//! start-line --profile F --project P --lane L KEY   the row's raw line on that board, or nothing (core.sh)

use super::candidates::{keyed_rows, notes};
use super::op::{text_out, Ops};
use super::sys;
use crate::call::need;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub(super) const OPS: &Ops =
    &[
        ("promote-feed", &[], 0, |_| {
            Ok(feed_text().map_or(1, |t| text_out(&t)))
        }),
        (
            "start-line",
            &["--profile", "--project", "--lane"],
            1,
            |c| {
                let prof = c.flag("--profile").unwrap_or("");
                let (project, lane) = (need(c, "--project")?, need(c, "--lane")?);
                Ok(start_line(prof, project, lane, c.word(0, "a row key")?)
                    .map_or(0, |l| text_out(&l)))
            },
        ),
    ];

/// The cached feed while it is younger than `ttl` seconds. A file dated in the future (a clock stepped
/// back) is no fresh copy.
fn fresh(file: &Path, ttl: u64) -> Option<String> {
    let age = std::fs::metadata(file)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()?;
    let text = (age.as_secs() < ttl).then(|| std::fs::read_to_string(file).ok())??;
    (!text.is_empty()).then_some(text)
}

/// The feed holds every project's rows, so the owner alone reads the copy. One that cannot be written is
/// only a read the next promote makes again.
fn keep(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = PathBuf::from(format!("{}.{}", file.display(), std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// promote_feed: the board feed, `## Waiting` rows with it, a copy reused DISPATCH_FEED_TTL seconds (0 reads
/// every time). A loop of hand promotes each read the whole board: 237 items added in an hour while
/// `notes board --json` held a core at 100% (2026-12-01, ar-7228). What a promote takes from it (a brief,
/// `since`, the parent counts, the sprints) does not move in seconds, and a row started meanwhile is refused by
/// the claim. None when notes failed, which caches nothing.
pub(super) fn feed_text() -> Option<String> {
    let file = PathBuf::from(sys::or_home(
        "DISPATCH_FEED_CACHE",
        ".cache/fleet-dispatch/promote-feed.json",
    ));
    // mechanism: how long a loop of promotes reuses one board read, a cache bound
    let ttl = sys::var("DISPATCH_FEED_TTL").map_or(20, |t| t.parse().unwrap_or(0));
    if let Some(t) = fresh(&file, ttl) {
        return Some(t);
    }
    let text = read_feed()?;
    if ttl > 0 {
        let _ = keep(&file, &text);
    }
    Some(text)
}

/// The board feed as it reads now, no copy of it used or kept.
pub(super) fn read_feed() -> Option<String> {
    let r = sys::read(&["notes", "board", "--json", "--waiting"], None);
    r.ok().then_some(r.out)
}

/// A row's string field; "" for none.
pub(super) fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.at(key).as_str().unwrap_or("")
}

/// The feed's row of that project and id, on Tasks or in Waiting.
pub(super) fn row_of<'a>(feed: &'a Value, project: &str, id: &str) -> Option<&'a Value> {
    let rows = feed.at("rows").items().iter();
    rows.chain(feed.at("waiting").items())
        .find(|r| r.at("project").as_str() == Some(project) && r.at("id").as_str() == Some(id))
}

/// The row's details, a line each.
pub(super) fn details(row: Option<&Value>) -> String {
    let lines = row.map_or(&[][..], |r| r.at("details").items());
    lines.iter().map(Value::text).collect::<Vec<_>>().join("\n")
}

/// The board's rows as `key TAB raw line`, on every release: a row is found by its key wherever it is aimed.
/// Read on the open release alone, a watch red's row aimed at a later one was refused as "not on the board as
/// given" every pass, so store-sync-fresh sat 7h paged with no item (2026-12-01, ar-7282).
pub(super) fn all_rows(prof: &str, project: &str, lane: &str) -> String {
    let mut w = vec!["ptask", project];
    if lane == "agent" {
        w.extend(["--owner", "agent"]);
    }
    w.extend(["list", "--all"]);
    keyed_rows(&notes(prof, &w))
}

/// The raw line of that key on the board, else of the open row with that id in `## Waiting`, which
/// `ptask list` leaves out: its own gates then answer, a pending one by name, and a cleared one is not "not on the
/// board" until the next pass moves the row to Tasks (ar-10666, ar-10764).
pub(super) fn start_line(prof: &str, project: &str, lane: &str, key: &str) -> Option<String> {
    let rows = all_rows(prof, project, lane);
    let line = rows
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .find(|(k, _)| *k == key);
    if let Some((_, l)) = line.filter(|(_, l)| !l.is_empty()) {
        return Some(l.to_string());
    }
    let r = sys::read(&["notes", "board", "--json", "--id", key], None);
    let feed = json::parse(&r.out)?;
    let row = row_of(&feed, project, key)?;
    let is = |k: &str, want: &str| row.at(k).as_str() == Some(want);
    (is("section", "waiting") && is("state", "open") && is("owner", lane))
        .then(|| row.at("raw").text())
}

/// Whether an ingest event is the human's own words: a `want` of one of their surfaces, whoever relays it;
/// `--want human` added outside any session by no named tool (a terminal, the human's Start); or
/// `#requested` written by their hand.
fn human_said(e: &Value) -> bool {
    let at = |k: &str| crate::dispatch::key_text(e, k);
    let (want, by) = (at("want"), at("by"));
    let hand = at("session_id").is_empty() && (by.is_empty() || by == "human");
    let said = ["text", "row", "why"].iter().map(|k| e.at(k));
    matches!(want.as_str(), "focus" | "voice" | "request" | "meeting")
        || (want == "human" && matches!(at("action").as_str(), "added" | "dup") && hand)
        || (by == "human"
            && hand
            && said
                .into_iter()
                .find(|v| v.truthy())
                .is_some_and(|v| v.text().contains("#requested")))
}

/// Whose words the row's `#requested` is, as notes' ingest record says: `human`, `agent` for a row added or
/// filed with none of theirs (a session's follow-up, the outbox), None for one the record does not reach, so
/// its tag keeps its word.
fn asker_in(log: &str, id: &str) -> Option<&'static str> {
    let own: Vec<Value> = log
        .lines()
        .filter(|l| l.contains(id))
        .filter_map(json::parse)
        .filter(|e| e.at("id").as_str() == Some(id))
        .collect();
    if own.iter().any(human_said) {
        return Some("human");
    }
    own.iter()
        .any(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
        .then_some("agent")
}

pub(super) fn asker(id: &str) -> Option<&'static str> {
    let file = agent_core::paths::home_state_dir("DISPATCH_NOTES_INGEST", "notes/ingest.jsonl");
    let log = std::fs::read(file).ok()?;
    asker_in(&String::from_utf8_lossy(&log), id)
}

/// A row's `asked` date and its asker, for one tagged requested: what a fresh ask is measured from (ASK_JQ),
/// and whether human_ask reads it as the human's.
pub(super) fn asked(row: Option<&Value>, id: &str) -> (String, &'static str) {
    let since = row
        .map(|r| crate::dispatch::key_text(r, "since"))
        .unwrap_or_default();
    (since, asker(id).unwrap_or(""))
}

/// candidates_drop: a promoted row leaves the last pass's list now, so the hub's Candidates fold does not
/// offer it again before the next pass. The file keeps the pass's mtime, the fold's `as of`.
pub(super) fn candidates_drop(project: &str, lane: &str, key: &str) {
    let file = PathBuf::from(sys::state()).join("candidates.jsonl");
    let _ = drop_in(&file, project, lane, key);
}

fn drop_in(file: &Path, project: &str, lane: &str, key: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(file)?;
    let is = |v: &Value, k: &str, want: &str| v.at(k).as_str() == Some(want);
    let kept: String = text
        .lines()
        .filter(|l| {
            json::parse(l).is_none_or(|v| {
                !(is(&v, "project", project) && is(&v, "owner", lane) && is(&v, "key", key))
            })
        })
        .map(|l| format!("{l}\n"))
        .collect();
    if kept == text {
        return Ok(());
    }
    let at = std::fs::metadata(file)?.modified()?;
    let tmp = PathBuf::from(format!("{}.{}", file.display(), std::process::id()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(kept.as_bytes())?;
    f.set_modified(at)?;
    std::fs::rename(&tmp, file)
}

/// The `id:` notes prints for a row its `start` claimed.
pub(super) fn started_id(out: &str) -> Option<String> {
    let id = Ere::new("^  id:(.*)$");
    out.lines().map(|l| id.group(l, 1)).find(|i| !i.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    #[test]
    fn a_row_is_read_from_tasks_or_waiting_by_project_and_id() {
        let f = json::parse(
            r#"{"rows":[{"project":"app","id":"a-1","details":["goal: g","check: c"]}],
                "waiting":[{"project":"app","id":"a-2"}]}"#,
        )
        .unwrap();
        assert_eq!(details(row_of(&f, "app", "a-1")), "goal: g\ncheck: c");
        assert!(row_of(&f, "app", "a-2").is_some());
        assert_eq!(details(row_of(&f, "app", "a-2")), "");
        // NEGATIVE CONTROL: another project's row of that id
        assert!(row_of(&f, "web", "a-1").is_none());
    }

    #[test]
    fn the_asker_is_the_human_only_on_their_own_words() {
        let one = |e: &str| asker_in(e, "a-1");
        for e in [
            r#"{"id":"a-1","want":"voice","session_id":"s"}"#,
            r#"{"id":"a-1","want":"human","action":"added"}"#,
            r#"{"id":"a-1","by":"human","action":"tagged","text":"x #requested"}"#,
        ] {
            assert_eq!(one(e), Some("human"), "{e}");
        }
        // a session's own `--want human`, a named tool's, and an outbox filing are the fleet's
        for e in [
            r#"{"id":"a-1","want":"human","action":"added","session_id":"s"}"#,
            r#"{"id":"a-1","want":"human","action":"added","by":"outbox"}"#,
            r#"{"id":"a-1","action":"filed"}"#,
        ] {
            assert_eq!(one(e), Some("agent"), "{e}");
        }
        // NEGATIVE CONTROL: a row the record does not reach, or only touches
        assert_eq!(one(r#"{"id":"a-12","action":"added"}"#), None);
        assert_eq!(one(r#"{"id":"a-1","action":"moved"}"#), None);
    }

    #[test]
    fn a_promoted_row_leaves_the_snapshot_and_its_time_stays() {
        let d = Scratch::new("candidates-drop");
        let f = d.0.join("candidates.jsonl");
        let keep = r#"{"project":"app","owner":"human","key":"a-1"}"#;
        write(
            &f,
            &format!("{{\"project\":\"app\",\"owner\":\"agent\",\"key\":\"a-1\"}}\n{keep}\n"),
        );
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let open = std::fs::File::options().write(true).open(&f).unwrap();
        open.set_modified(at).unwrap();
        drop_in(&f, "app", "agent", "a-1").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), format!("{keep}\n"));
        assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), at);
        // NEGATIVE CONTROL: no snapshot is made where there is none
        let none = d.0.join("none.jsonl");
        assert!(drop_in(&none, "app", "agent", "a-1").is_err() && !none.exists());
    }

    #[test]
    fn the_feed_copy_serves_until_its_ttl_and_never_from_the_future() {
        let d = Scratch::new("promote-feed");
        let f = d.0.join("sub/feed.json");
        assert_eq!(fresh(&f, 20), None);
        keep(&f, "{}").unwrap();
        assert_eq!(fresh(&f, 20).as_deref(), Some("{}"));
        assert_eq!(fresh(&f, 0), None);
        let mode =
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&f).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
        let ahead = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        let open = std::fs::File::options().write(true).open(&f).unwrap();
        open.set_modified(ahead).unwrap();
        assert_eq!(fresh(&f, 20), None);
    }

    #[test]
    fn a_started_rows_id_is_its_indented_line() {
        assert_eq!(started_id("started: x\n  id:ar-9\n"), Some("ar-9".into()));
        assert_eq!(started_id("started: x id:ar-9"), None);
    }
}
