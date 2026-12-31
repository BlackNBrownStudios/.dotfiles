//! The chain count's link KPIs and the started rows nothing owns, read in process:
//!
//! - [`links`]: chain.rs's seven `key=value` lines over the queue, the board, the projects and the CI
//!   rows; a source that could not be read is one its KPIs print `?` for. Its
//!   `board_orphan_started=` array becomes the count of those rows first seen orphaned for the
//!   dispatch reap grace or longer, kept in `chain.orphans.tsv` of the bench store under its lock
//!   (orphans.rs), and `?` while a store sync is behind.
//! - [`orphan_started_rows`]: those rows by name, read only, for the lines under the chain table.
//! - [`row_owners`]: the board rows an item or a gated row owns, or that nothing does (links_rules.rs).
//! - [`landed_named`]: the open epics whose every leaf has landed.

use super::chain_run::{bench_dir, feed_values, owned, Run};
use super::conf;
use super::io::{self, Cache};
use super::reads;
use crate::bench::{chain, orphans};
use crate::links_rules::{self, Owners};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// What the link KPIs read, each None when its source could not be read.
struct Reads {
    items: Option<Vec<Value>>,
    done: Option<Value>,
    feed: Option<Vec<Value>>,
    ci: Option<Value>,
}

/// The link KPIs at the run's clock, the started orphans counted as held; None when a source read
/// cannot be answered.
pub(super) fn links(r: &Run) -> Option<String> {
    let src = sources(r);
    let (orphans, epics) = rules(r, &src)?;
    let reopens = orphans::row_last(&reads::ingest_path(r.cache), &["reopened"]);
    let l = chain::Links {
        t: r.t,
        days: r.days(),
        fix: r.fix,
        grace: crate::dispatch_constants::DISPATCH_REAP_GRACE,
        items: src.items.map(Value::Arr),
        done: src.done,
        feed: src
            .feed
            .map(|f| f.into_iter().next().unwrap_or(Value::Null)),
        ci: src.ci,
        reopens: json::parse(&reopens).unwrap_or(Value::Obj(vec![])),
        orphans,
        epics,
    };
    let lines = chain::lines(&l).map_err(|e| store_said(&e)).ok()?;
    if lines.is_empty() {
        return None;
    }
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    Some(held(r, &text))
}

/// What a store op said of its failure, now that the op runs in process.
fn store_said(e: &str) {
    io::say(&format!("store: {e}"));
}

/// The queue's active items, the done items since the window opened, the board feed and the claimed
/// CI rows.
fn sources(r: &Run) -> Reads {
    let since = clock::local_day(r.t - (r.days() + 1) * 86400);
    let (rc, done) = r.read("BENCH_DONE_ITEMS_CMD", &["--since".into(), since]);
    let ci = PathBuf::from(bench_dir()).join("pr-ci.jsonl");
    Reads {
        items: owned(r.cache),
        done: (rc == 0)
            .then(|| json::slurp(&done, "a read").ok())
            .flatten()
            .map(Value::Arr),
        feed: feed_values(r.cache),
        ci: agent_core::paths::readable(&ci)
            .then(|| ci_claimed(&ci))
            .flatten(),
    }
}

/// The claimed merges of the CI record (core.sh ci_claimed) in one array.
fn ci_claimed(ci: &Path) -> Option<Value> {
    let text = fs::read_to_string(ci).ok()?;
    let rows = json::slurp(&text, "the CI record").ok()?;
    let claimed = rows.into_iter().filter(|v| {
        let s = v.at("session_id");
        s.truthy() && s.as_str() != Some("")
    });
    Some(Value::Arr(claimed.collect()))
}

/// links_rules: the orphan ids and the landed epic ids the links read, each only when its sources
/// were read; None when a rule that ran failed.
fn rules(r: &Run, src: &Reads) -> Option<(Option<Value>, Option<Value>)> {
    let Some(feed) = &src.feed else {
        return Some((None, None));
    };
    let orphans = match &src.items {
        Some(items) => Some(row_owners(items, feed, Owners::OrphanIds)?),
        None => None,
    };
    let epics = match reads::projects(r.cache) {
        Some(projects) => {
            let ids = landed_records(feed, projects)?
                .iter()
                .map(|e| e.at("id").clone())
                .collect();
            Some(Value::Arr(ids))
        }
        None => None,
    };
    Some((orphans, epics))
}

/// The one value of a read the store took whole on stdin; an error naming it when there is not
/// exactly one.
fn one(vals: &[Value], name: &str) -> Result<Value, String> {
    match vals {
        [v] => Ok(v.clone()),
        _ => Err(format!("{name}: not one JSON value")),
    }
}

/// The started board rows the `items` or a gated row owns (`OwnedIndices`) or none does (`OrphanIds`);
/// None, said on stderr, when the feed is not one board.
pub(super) fn row_owners(items: &[Value], feed: &[Value], form: Owners) -> Option<Value> {
    let gated: Vec<Value> = feed
        .iter()
        .flat_map(|f| links_rules::gated_rows(f, conf::BOARD_GATED_RE))
        .collect();
    one(feed, "row-owners: the board feed")
        .and_then(|board| links_rules::row_owners(items, &gated, &board, form))
        .map_err(|e| store_said(&e))
        .ok()
}

/// The open epics whose every leaf has landed, each `{id, project, done, ...}`, over the board feed
/// and the projects rollup; None, said on stderr, when either is not one value.
fn landed_records(feed: &[Value], projects: Vec<Value>) -> Option<Vec<Value>> {
    let map = fs::read_to_string(super::review::map_file())
        .ok()
        .and_then(|t| json::parse(t.trim()))
        .unwrap_or(Value::Null);
    let board = one(feed, "landed-epics: the board feed");
    let projects = one(&projects, "landed-epics: the projects");
    board
        .and_then(|b| links_rules::landed_epics_of(&projects?, &b, &map))
        .map_err(|e| store_said(&e))
        .ok()
}

/// The landed epics `landed_unverified` counts, as `{id, project, done}` records, for the lines under
/// the chain table; None when the board or the projects cannot be read.
pub(super) fn landed_named(cache: &Cache) -> Option<Vec<Value>> {
    landed_records(&feed_values(cache)?, reads::projects(cache)?)
}

/// The sightings file of the orphaned rows at `t`: `chain.orphans.tsv` of the bench store.
fn sight(dir: &Path, t: i64) -> orphans::Sight<'_> {
    orphans::Sight {
        dir,
        name: "orphans",
        now: t,
        gap: conf::CHAIN_ORPHAN_GAP_S,
        grace: crate::dispatch_constants::DISPATCH_REAP_GRACE,
    }
}

/// The link lines with the started orphans counted as held, the sightings rewritten to hold just them
/// (waiting CHAIN_LOCK_WAIT_S for the lock); a count of one or more reads `?` while a store sync is
/// behind.
fn held(r: &Run, links: &str) -> String {
    let Ok(wait) = conf::get("CHAIN_LOCK_WAIT_S").parse::<u64>() else {
        store_said("orphan-held: CHAIN_LOCK_WAIT_S is no whole number");
        return String::new();
    };
    let dir = PathBuf::from(bench_dir());
    let s = sight(&dir, r.t);
    let held = |rows: &str| -> Result<usize, String> {
        Ok(orphans::held(&s, &orphan_rows(rows)?, Some(wait))?.len())
    };
    let out = orphan_lines(links, held);
    if !counted(&out) || stores_behind(r.cache).is_empty() {
        return out;
    }
    unless_behind(&out)
}

/// `<project>:<id>` of each row board_orphan_started counts, one a line: orphaned now and first seen
/// orphaned for the dispatch reap grace or more before `t` (read only); none when the board or the
/// queue cannot be read.
pub(super) fn orphan_started_rows(t: i64, cache: &Cache) -> Option<String> {
    let feed = feed_values(cache)?;
    let (rc, items) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        return None;
    }
    let items = json::slurp(&items, "a read").ok()?;
    let rows = strings(&row_owners(&items, &feed, Owners::OrphanIds)?).ok()?;
    let dir = PathBuf::from(bench_dir());
    let held = orphans::held(&sight(&dir, t), &rows, None)
        .map_err(|e| store_said(&e))
        .ok()?;
    Some(held.iter().map(|r| format!("{r}\n")).collect())
}

/// Nothing while every store sync is current, else the probe's first red line (orphans.rs
/// stores_behind, kept in the pass's read cache).
pub(super) fn stores_behind(cache: &Cache) -> String {
    let probe = conf::get("BENCH_SYNC_CMD");
    orphans::stores_behind(&probe, Some(&cache.dir))
        .trim_end_matches('\n')
        .to_string()
}

/// The links' line whose JSON array of rows [`held`] turns into their held count.
const ORPHAN_KEY: &str = "board_orphan_started=";

/// The lines with the `board_orphan_started=` array replaced by `held`'s count of it, `?` on its error.
fn orphan_lines(text: &str, held: impl Fn(&str) -> Result<usize, String>) -> String {
    text.lines()
        .map(|l| match l.strip_prefix(ORPHAN_KEY) {
            Some(rows) if rows.starts_with('[') => match held(rows) {
                Ok(n) => format!("{ORPHAN_KEY}{n}\n"),
                Err(_) => format!("{ORPHAN_KEY}?\n"),
            },
            _ => format!("{l}\n"),
        })
        .collect()
}

/// Whether the lines count one orphaned row or more: only then is the store sync asked.
fn counted(lines: &str) -> bool {
    lines.lines().any(|l| {
        l.strip_prefix(ORPHAN_KEY)
            .and_then(|n| n.chars().next())
            .is_some_and(|d| matches!(d, '1'..='9'))
    })
}

/// The lines with the `board_orphan_started=` count unreadable, while a store sync is behind.
fn unless_behind(lines: &str) -> String {
    lines
        .lines()
        .map(|l| {
            if l.starts_with(ORPHAN_KEY) {
                format!("{ORPHAN_KEY}?\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect()
}

/// The "<project>:<id>" rows of a JSON array of strings.
fn orphan_rows(text: &str) -> Result<Vec<String>, String> {
    let rows = json::parse(text).ok_or_else(|| "orphan-held: the rows are no JSON".to_string())?;
    strings(&rows)
}

fn strings(rows: &Value) -> Result<Vec<String>, String> {
    if !matches!(rows, Value::Arr(_)) {
        return Err("orphan-held: the rows are a JSON array".into());
    }
    rows.items()
        .iter()
        .map(|r| r.as_str().map(String::from))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "orphan-held: the rows hold strings".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_lines_count_the_array_and_pass_the_rest() {
        let held = |r: &str| Ok(orphan_rows(r)?.len());
        let text =
            "untracked_merged_prs=1\nboard_orphan_started=[\"a:1\",\"b:2\"]\nmerged_open_rows=0\n";
        assert_eq!(
            orphan_lines(text, held),
            "untracked_merged_prs=1\nboard_orphan_started=2\nmerged_open_rows=0\n"
        );
        assert_eq!(
            orphan_lines("board_orphan_started=?\n", held),
            "board_orphan_started=?\n"
        );
        assert_eq!(
            orphan_lines("board_orphan_started=[1]\n", held),
            "board_orphan_started=?\n"
        );
        assert!(orphan_rows("{}").is_err());
    }

    #[test]
    fn a_count_of_one_or_more_asks_the_sync_and_reads_unreadable_while_behind() {
        let lines = "untracked_merged_prs=1\nboard_orphan_started=12\nmerged_open_rows=0\n";
        assert!(counted(lines));
        for none in [
            "board_orphan_started=0\n",
            "board_orphan_started=?\n",
            "x_board_orphan_started=3\n",
            "",
        ] {
            assert!(!counted(none), "{none}");
        }
        assert_eq!(
            unless_behind(lines),
            "untracked_merged_prs=1\nboard_orphan_started=?\nmerged_open_rows=0\n"
        );
    }

    #[test]
    fn a_store_read_whole_is_one_value() {
        let v = |s: &str| json::parse(s).unwrap();
        assert_eq!(one(&[v("{}")], "x"), Ok(v("{}")));
        assert!(one(&[], "x").is_err());
        assert!(one(&[v("1"), v("2")], "x").is_err());
    }
}
