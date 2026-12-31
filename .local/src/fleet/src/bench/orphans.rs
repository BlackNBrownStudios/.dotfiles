//! The chain event log's reopens (`row-last`) and board_orphan_started's first sightings
//! (`orphan-held`). Shared links_rules.rs finds the orphaned rows; these take its
//! rows as a JSON array (`--rows`) or the chain-links lines on stdin. The
//! sightings code also keeps ready_unstarted_h's first sightings (ready.rs), under its own name.
//! `started` is board_orphan_started's one reader: the count kpi, chain and ledger print and the
//! line naming its rows under the chain table are both one call of it (native/chain_links.rs `reading`), so one
//! run cannot print three values (ar-12833: null in kpi, 1 in chain, 0 in ledger on 2026-12-31).
//! `stores_behind` is the store sync gate it applies.
//! board_orphan_started joins the queue (~/.agent) and the board (~/.notes), each synced across hosts
//! on its own, so while one is behind, a row closed on another host reads as a started row no item
//! owns: store-sync-fresh's red, not an orphan, so the KPI reads `?` (ar-6517: razer-laptop's notes
//! sync stopped 2026-12-02 11:08 to 16:54, and rows closed on cachyos tripped it twice). The probe
//! runs only for a count of 1 or more, as it reaches every worker.

use agent_core::files::{flock_within, Mode};
use fleet_base::clock::epoch;
use fleet_base::json::{self, Value};
use std::fs::{self, OpenOptions};
use std::path::Path;

/// `{"<from>:<id>": <epoch of its newest event>}` over the ingest record's lines that name one of
/// `actions` (literal words, as the grep -E alternation held), compact JSON. `{}` when the record
/// cannot be read: the KPI reading it then over-counts, never hides a lost close.
pub fn row_last(ingest: &Path, actions: &[&str]) -> String {
    let Ok(bytes) = fs::read(ingest) else {
        return "{}".into();
    };
    let text = String::from_utf8_lossy(&bytes);
    let marks: Vec<String> = actions
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    let mut last: Vec<(String, i64)> = Vec::new();
    for line in text
        .split('\n')
        .filter(|l| marks.iter().any(|m| l.contains(m)))
    {
        let Some(e) = json::parse(line).filter(|v| matches!(v, Value::Obj(_))) else {
            continue;
        };
        let (id, from) = (e.or("id", &Value::Null), e.or("from", &Value::Null));
        let named = |v: &Value| v.as_str() != Some("") && !matches!(v, Value::Null);
        if !named(id) || !named(from) || !matches!(e.at("ts"), Value::Str(_)) {
            continue;
        }
        let Some(t) = e.at("ts").as_str().and_then(epoch) else {
            continue;
        };
        let k = format!("{}:{}", from.text(), id.text());
        match last.iter_mut().find(|(x, _)| *x == k) {
            Some(slot) => slot.1 = slot.1.max(t),
            None => last.push((k, t.max(0))),
        }
    }
    Value::Obj(
        last.into_iter()
            .map(|(k, t)| (k, Value::Num(t as f64)))
            .collect(),
    )
    .to_json()
}

/// What the sightings file holds and how a count reads it.
pub struct Sight<'a> {
    pub dir: &'a Path,
    /// the file's name: `DIR/chain.<name>.tsv`, locked by `chain.<name>.lock`
    pub name: &'a str,
    pub now: i64,
    /// a file written this long before `now` holds no sighting (CHAIN_ORPHAN_GAP_S)
    pub gap: i64,
    /// the reap's grace: a row counts once first seen this long before `now`
    pub grace: i64,
}

impl Sight<'_> {
    fn path(&self, ext: &str) -> std::path::PathBuf {
        self.dir.join(format!("chain.{}.{ext}", self.name))
    }
}

/// `{row: first sighting}` for each of `rows`: the sighting `text` (the file: the epoch of the
/// count that wrote it, then one `row<TAB>epoch` a line) holds for it, else `now`.
fn firsts(text: &str, s: &Sight, rows: &[String]) -> Vec<(String, f64)> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let at = lines
        .first()
        .and_then(|l| l.parse::<f64>().ok())
        .filter(|x| x.is_finite())
        .unwrap_or(0.0);
    let now = s.now as f64;
    let mut seen: Vec<(&str, f64)> = Vec::new();
    if now - at < s.gap as f64 {
        for l in lines.iter().skip(1) {
            let mut f = l.split('\t');
            if let (Some(r), Some(e), None) = (f.next(), f.next(), f.next()) {
                if !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit()) {
                    seen.push((r, e.parse().unwrap_or(0.0)));
                }
            }
        }
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    for r in rows {
        let first = seen
            .iter()
            .rev()
            .find(|(k, _)| k == r)
            .map_or(now, |(_, e)| e.min(now));
        match out.iter_mut().find(|(k, _)| k == r) {
            Some(slot) => slot.1 = first,
            None => out.push((r.clone(), first)),
        }
    }
    out
}

/// The rows first seen orphaned `grace` or more before now. With `keep` (the count's own pass,
/// holding `wait` seconds for the lock) the file is rewritten to hold just these rows, so two counts
/// at once lose no sighting; without it the file is only read.
pub fn held(s: &Sight, rows: &[String], keep: Option<u64>) -> Result<Vec<String>, String> {
    let cut = (s.now - s.grace) as f64;
    Ok(seen(s, rows, keep)?
        .into_iter()
        .filter(|(_, f)| *f <= cut)
        .map(|(k, _)| k)
        .collect())
}

/// Each of `rows` with its first sighting, as held reads them (`keep` the same).
pub fn seen(s: &Sight, rows: &[String], keep: Option<u64>) -> Result<Vec<(String, f64)>, String> {
    match keep {
        None => Ok(firsts(&read(&s.path("tsv")), s, rows)),
        Some(wait) => sight(s, rows, wait),
    }
}

fn read(p: &Path) -> String {
    fs::read(p).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).into_owned(),
    )
}

/// firsts, with the file rewritten under its own lock (chain_verbs.rs snapshot holds chain.lock across its
/// count, a different file).
fn sight(s: &Sight, rows: &[String], wait: u64) -> Result<Vec<(String, f64)>, String> {
    let (file, lock) = (s.path("tsv"), s.path("lock"));
    let bad = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
    fs::create_dir_all(s.dir).map_err(|e| bad(s.dir, e))?;
    let held = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock)
        .map_err(|e| bad(&lock, e))?;
    let _held = flock_within(held, Mode::Exclusive, wait)
        .map_err(|e| bad(&lock, e))?
        .ok_or_else(|| format!("{}: not free in {wait}s", lock.display()))?;
    let all = firsts(&read(&file), s, rows);
    let mut text = format!("{}\n", s.now);
    for (k, f) in &all {
        text.push_str(&format!("{k}\t{}\n", json::num(*f)));
    }
    agent_core::files::replace(&file, text).map_err(|e| bad(&file, e))?;
    Ok(all)
}

/// One reading of board_orphan_started: the rows held past the reap's grace, or the store sync
/// that is behind, while the rows cannot be told from rows closed on another host.
#[derive(Debug, PartialEq)]
pub enum Started {
    Rows(Vec<String>),
    Behind(String),
}

/// The words before a sync's red line, in the note under the table and on stderr.
const BEHIND_NOTE: &str =
    "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): ";

impl Started {
    /// The count the KPI prints: how many rows, `?` while a store sync is behind.
    pub fn count(&self) -> String {
        match self {
            Started::Rows(r) => r.len().to_string(),
            Started::Behind(_) => "?".into(),
        }
    }

    /// The line under the chain table: the rows it counts, or the sync that is behind; nothing for none.
    pub fn note(&self) -> String {
        match self {
            Started::Rows(r) if r.is_empty() => String::new(),
            Started::Rows(r) => format!("board_orphan_started: {}\n", r.join(", ")),
            Started::Behind(l) => format!("{BEHIND_NOTE}{l}\n"),
        }
    }
}

/// board_orphan_started's one reader: `rows` held past the reap's grace ([`held`], `keep` the same),
/// and with `probe` (BENCH_SYNC_CMD) a count of 1 or more is [`Started::Behind`] while a store sync is
/// behind. The probe runs only then, as it reaches every worker; `cache` keeps its answer a pass.
pub fn started(
    s: &Sight,
    rows: &[String],
    keep: Option<u64>,
    probe: Option<&str>,
    cache: Option<&Path>,
) -> Result<Started, String> {
    let held = held(s, rows, keep)?;
    let behind = match probe {
        Some(p) if !held.is_empty() => stores_behind(p, cache),
        _ => String::new(),
    };
    Ok(match behind.is_empty() {
        true => Started::Rows(held),
        false => Started::Behind(behind),
    })
}

/// The file under the read cache that holds one pass's answer, so the probe's ssh to each worker
/// runs once a pass.
const BEHIND_CACHE: &str = "stores-behind";

/// The lines the store sync probe prints while a sync is behind (store-sync-age's red words).
const BEHIND_REDS: [&str; 3] = ["store sync stuck", "store sync stale", "store sync lost"];

/// Nothing while every store sync is current, else the probe's first red line. `probe` is
/// BENCH_SYNC_CMD's words (store-sync-fresh's probe), split as bash's unquoted expansion splits them,
/// run with stdout and stderr as one text. Only exit 1 with a red line is a sync behind: any other
/// failure is a probe that could not say, so the rows still count. Each answer says why on stderr.
/// With `cache` (the pass's read cache dir) the first answer is kept there and read back after.
fn stores_behind(probe: &str, cache: Option<&Path>) -> String {
    let kept = cache.map(|d| d.join(BEHIND_CACHE));
    if let Some(f) = kept.as_ref().filter(|f| f.exists()) {
        return read(f);
    }
    let words: Vec<&str> = probe
        .split(crate::bench::routes::is_ifs)
        .filter(|w| !w.is_empty())
        .collect();
    let (rc, out) = match words.split_first() {
        None => (0, String::new()),
        Some((w, rest)) => {
            let mut c = std::process::Command::new(w);
            c.args(rest);
            let o = crate::shepherd::sys::run_both(c);
            (o.rc, o.out)
        }
    };
    let (behind, note) = behind_of(probe, rc, &out);
    if let Some(n) = note {
        crate::bench::routes::say(&n);
    }
    if let Some(f) = kept {
        // lossy: the pass's read cache; without it the next section runs the probe again
        let _ = fs::write(f, &behind);
    }
    behind
}

/// The probe's answer: its first red line when it exited 1 with one, else nothing; and the line
/// that says which, none when it exited 0.
fn behind_of(probe: &str, rc: i32, out: &str) -> (String, Option<String>) {
    let red = out
        .lines()
        .find(|l| BEHIND_REDS.iter().any(|r| l.contains(r)));
    match red.filter(|_| rc == 1) {
        Some(l) => (
            l.to_string(),
            Some(format!("{BEHIND_NOTE}{l}")),
        ),
        None if rc == 0 => (String::new(), None),
        None => (
            String::new(),
            Some(format!("board_orphan_started: counted, the store sync probe could not say ({probe} exit {rc})")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{logging_stub, stub_last_call, write, Scratch};

    #[test]
    fn behind_of_reads_a_sync_behind_only_from_exit_1_with_a_red_line() {
        let out = "this machine: store sync current: last COMPLETE 0 min ago (limit 30)\nnotes store sync stuck: a merge conflict\nstore sync stale: x";
        let (b, n) = behind_of("sync-stub", 1, out);
        assert_eq!(b, "notes store sync stuck: a merge conflict");
        assert_eq!(n.unwrap(), "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict");
        assert_eq!(behind_of("p", 0, ""), (String::new(), None));
        // a red line under any other exit, or exit 1 with none, is a probe that could not say
        for (rc, out) in [
            (2, "store sync lost: y"),
            (1, "unreadable: /x/sync.log is missing"),
            (127, ""),
        ] {
            let (b, n) = behind_of("timeout 30 probe", rc, out);
            assert_eq!(b, "");
            assert_eq!(n.unwrap(), format!("board_orphan_started: counted, the store sync probe could not say (timeout 30 probe exit {rc})"));
        }
    }

    #[test]
    fn stores_behind_runs_the_probe_once_a_pass_and_an_empty_probe_is_current() {
        let s = Scratch::new("stores-behind");
        let (bin, cache) = (s.0.join("bin"), s.0.join("cache"));
        fs::create_dir_all(&cache).unwrap();
        let stub = logging_stub(&bin, 1, "store sync current\nnotes store sync lost: gone\n");
        let words = format!("  {stub}\t--notes ");
        assert_eq!(stores_behind(&words, None), "notes store sync lost: gone");
        assert_eq!(stub_last_call(&bin), "--notes");
        assert_eq!(
            stores_behind(&words, Some(&cache)),
            "notes store sync lost: gone"
        );
        // current now, but the pass already asked: its kept answer, no second probe
        logging_stub(&bin, 0, "");
        fs::remove_file(bin.join("stub.log")).unwrap();
        assert_eq!(
            stores_behind(&words, Some(&cache)),
            "notes store sync lost: gone"
        );
        assert_eq!(stub_last_call(&bin), "");
        assert_eq!(stores_behind(&words, None), "");
        assert_eq!(stores_behind(" ", None), "");
        assert_eq!(stores_behind("no-such-probe-p195", None), "");
    }

    fn rows(r: &[&str]) -> Vec<String> {
        r.iter().map(|s| s.to_string()).collect()
    }

    fn sight_at<'a>(dir: &'a Path, now: i64) -> Sight<'a> {
        Sight {
            dir,
            name: "orphans",
            now,
            gap: 100,
            grace: 30,
        }
    }

    #[test]
    fn row_last_keeps_each_rows_newest_matching_event() {
        let s = Scratch::new("row-last");
        let f = s.0.join("ingest.jsonl");
        write(
            &f,
            concat!(
                "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"a-1\",\"ts\":\"1970-01-01T00:00:10Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"a-1\",\"ts\":\"1970-01-01T00:00:50Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"a-1\",\"ts\":\"1970-01-01T00:00:20Z\"}\n",
                "{\"action\":\"added\",\"from\":\"p\",\"id\":\"a-2\",\"ts\":\"1970-01-01T00:01:00Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"\",\"id\":\"a-3\",\"ts\":\"1970-01-01T00:01:00Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"q\",\"id\":7,\"ts\":\"1970-01-01T00:02:00+00:00\"}\n",
                "{\"action\":\"reopened\",\"from\":\"q\",\"id\":\"a-4\",\"ts\":5}\n",
                "not json \"action\":\"reopened\"\n",
            ),
        );
        assert_eq!(row_last(&f, &["reopened"]), r#"{"p:a-1":50,"q:7":120}"#);
        assert_eq!(
            row_last(&f, &["added", "reopened"]),
            r#"{"p:a-1":50,"p:a-2":60,"q:7":120}"#,
        );
    }

    #[test]
    fn row_last_floors_an_epoch_before_1970_at_zero() {
        let s = Scratch::new("row-last-floor");
        let f = s.0.join("ingest.jsonl");
        write(
            &f,
            "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"old\",\"ts\":\"1969-12-31T23:59:00Z\"}\n",
        );
        assert_eq!(row_last(&f, &["reopened"]), r#"{"p:old":0}"#);
    }

    #[test]
    fn row_last_reads_an_unreadable_record_as_none() {
        assert_eq!(row_last(Path::new("/no/such/ingest"), &["reopened"]), "{}");
    }

    #[test]
    fn firsts_take_the_file_while_the_gap_holds_and_never_exceed_now() {
        let s = sight_at(Path::new("."), 1000);
        let file = "950\np:1\t900\np:2\t2000\nbad line\np:3\tx\np:4\t10\t20\n";
        let f = firsts(file, &s, &rows(&["p:1", "p:2", "p:3", "p:9", "p:1"]));
        let want: Vec<(String, f64)> = [
            ("p:1", 900.0),
            ("p:2", 1000.0),
            ("p:3", 1000.0),
            ("p:9", 1000.0),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
        assert_eq!(f, want);
        // a file written a gap or more before now holds none
        let old = firsts("900\np:1\t800\n", &s, &rows(&["p:1"]));
        assert_eq!(old[0].1, 1000.0);
        let none = firsts("", &s, &rows(&["p:1"]));
        assert_eq!(none[0].1, 1000.0);
    }

    #[test]
    fn a_row_counts_once_it_has_been_seen_for_the_grace() {
        let s = Scratch::new("orphan-held");
        let first = held(&sight_at(&s.0, 1000), &rows(&["p:1", "p:2"]), Some(5)).unwrap();
        assert!(first.is_empty(), "first sighting is now: inside the grace");
        let text = read(&s.0.join("chain.orphans.tsv"));
        assert_eq!(text, "1000\np:1\t1000\np:2\t1000\n");
        // 40s later p:1 is still orphaned, p:2 is not
        let next = held(&sight_at(&s.0, 1040), &rows(&["p:1"]), Some(5)).unwrap();
        assert_eq!(next, rows(&["p:1"]));
        assert_eq!(read(&s.0.join("chain.orphans.tsv")), "1040\np:1\t1000\n");
        // a read-only look leaves the file alone and sees the same rows
        let seen = held(&sight_at(&s.0, 1045), &rows(&["p:1", "p:3"]), None).unwrap();
        assert_eq!(seen, rows(&["p:1"]));
        assert_eq!(read(&s.0.join("chain.orphans.tsv")), "1040\np:1\t1000\n");
        // p:2 dropped out of the file, so it starts over
        let back = held(&sight_at(&s.0, 1050), &rows(&["p:2"]), Some(5)).unwrap();
        assert!(back.is_empty());
    }

    #[test]
    fn an_unwritable_dir_is_a_failure() {
        let s = Scratch::new("orphan-held-bad");
        let blocker = s.0.join("file");
        write(&blocker, "x");
        assert!(held(
            &sight_at(&blocker.join("sub"), 10),
            &rows(&["p:1"]),
            Some(1)
        )
        .is_err());
    }

    #[test]
    fn started_gives_the_count_and_the_note_one_reading() {
        let s = Scratch::new("orphan-started");
        let (bin, cache) = (s.0.join("bin"), s.0.join("cache"));
        let at = |now| sight_at(&s.0, now);
        let stub = logging_stub(&bin, 1, "notes store sync stuck: a merge conflict\n");
        // nothing held yet: no rows, and the probe is not asked
        let none = started(&at(1000), &rows(&["p:1"]), Some(5), Some(&stub), None).unwrap();
        assert_eq!((none.count(), none.note()), ("0".into(), String::new()));
        assert_eq!(stub_last_call(&bin), "");
        let held = started(&at(1040), &rows(&["p:1"]), Some(5), None, None).unwrap();
        assert_eq!(held, Started::Rows(rows(&["p:1"])));
        assert_eq!(
            (held.count(), held.note()),
            ("1".into(), "board_orphan_started: p:1\n".into())
        );
        // a sync behind turns the same rows into no reading, in the count and the note alike
        fs::create_dir_all(&cache).unwrap();
        let behind = started(&at(1041), &rows(&["p:1"]), None, Some(&stub), Some(&cache)).unwrap();
        assert_eq!(behind.count(), "?");
        assert_eq!(
            behind.note(),
            "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict\n"
        );
    }
}
