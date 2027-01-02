//! The provider hold scan, once a pass: the runs of the last hold window that ended (done, in review,
//! or requeued on a provider end, whose end is its `requeued:` stamp, ar-3463) on an opencode or agy
//! harness with a source, each classified once by item_end into the provider-ends ledger. A run that
//! ended `provider` holds its source until its end plus the harness's `provider_hold_min`
//! (DISPATCH_PROVIDER_HOLD_MIN when it names none); ladder.rs `hold_why` reads the hold. One ledger row a
//! run, dropped once the run is older than the window. An item whose trainee run was sent back on a
//! provider end (`trainee-reject --end provider`, agent claude) carries `ladder_provider_end:`, read in
//! any state as that run on its `trainee:` harness, its hold counted from the stamp: the `end_reason:` a
//! start clears is gone once a kick restarts the row on claude before a pass reads it (ar-10063,
//! ar-11966). A run item_end cannot read (a worker that does not answer) is asked again next pass. The
//! scan is the dispatcher's, so a hold covers runs on every fleet worker, which a worker's own tail
//! could not.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! provider-hold-scan PROVIDER_ENDS <item-end's flags>   rewrite the ledger from the queue's recently ended runs (pass.sh provider_hold_scan)

use super::ladder::{harness_map, launcher_of};
use super::op::Ops;
use super::runend::{end_paths, item_end, ITEM_END_FLAGS};
use super::sys;
use crate::dispatch_constants::DISPATCH_PROVIDER_HOLD_MIN;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::json::{self, put_key as put, Value};

/// jq's `.key // alt` as text: a missing, null or false field reads `alt`; anything else its text.
fn or_text(it: &Value, key: &str, alt: &str) -> String {
    match it.at(key) {
        v if v.truthy() => v.text(),
        _ => alt.to_string(),
    }
}

/// A harness's hold in minutes: its `provider_hold_min`, else DISPATCH_PROVIDER_HOLD_MIN.
fn hold_min(map: &Value, h: &str) -> i64 {
    let v = map.at("harnesses").at(h).at("provider_hold_min");
    v.as_f64().map_or(DISPATCH_PROVIDER_HOLD_MIN, |m| m as i64)
}

/// The window in minutes: the longest hold of any harness with a source; None when none has one.
pub(crate) fn window(map: &Value) -> Option<i64> {
    let Value::Obj(kv) = map.at("harnesses") else {
        return None;
    };
    kv.iter()
        .filter(|(_, e)| !matches!(e.at("source"), Value::Null))
        .map(|(h, _)| hold_min(map, h))
        .max()
}

/// An item as the scan reads it: a trainee run sent back on a provider end is on claude, its harness
/// the `trainee:` stamp's and its end the `ladder_provider_end:` stamp, so that run is what is read,
/// whatever claude ran or ended since; a claude run's own end is no refusal of the ladder's source
/// (ar-4264: 9 ocfree trainee runs ended on a refusal with no hold, since the scan read the claude
/// item). None for one on a harness with no source, or one opencode or agy does not launch.
pub(crate) fn scanned(map: &Value, it: &Value) -> Option<Value> {
    let mut it = it.clone();
    let stamp = or_text(&it, "ladder_provider_end", "");
    let trainee = or_text(&it, "trainee", "");
    if !stamp.is_empty() && !trainee.is_empty() {
        let agent = trainee.split(':').next().unwrap_or("").to_string();
        it.put("agent", Value::Str(agent));
        it.put("end_reason", json::text("provider"));
        it.put("scan_end", Value::Str(stamp.clone()));
        it.put("scan_run", Value::Str(stamp));
    }
    let agent = match it.at("agent") {
        Value::Null => return None,
        a => a.text(),
    };
    let h = map.at("harnesses").at(&agent);
    (!matches!(h.at("source"), Value::Null)
        && matches!(launcher_of(map, &agent).as_str(), "opencode" | "agy"))
    .then_some(it)
}

/// One scanned item's run: its ledger key (`<slug>@<run>`: a requeued slug runs under a new session
/// id, and a ladder end is its stamp, so each run is read once), its end's epoch and the end it
/// already names (`-` for none).
struct Run {
    key: String,
    ended: i64,
    reason: String,
}

fn run_of(it: &Value, mtime: Mtime) -> Option<Run> {
    let state_end = if it.at("state").as_str() == Some("queued") {
        "requeued"
    } else {
        "finished"
    };
    let ended = match it.at("scan_end") {
        v if v.truthy() => v.text(),
        _ => or_text(it, state_end, "-"),
    };
    let last_session = match it.at("sessions") {
        v if v.truthy() => v
            .text()
            .split(' ')
            .rfind(|s| !s.is_empty())
            .map(str::to_string),
        _ => None,
    };
    let run = match it.at("scan_run") {
        v if v.truthy() => v.text(),
        _ => last_session.unwrap_or_else(|| "-".into()),
    };
    let ended = if ended == "-" {
        mtime(&or_text(it, "file", "-"))?
    } else {
        clock::epoch_of(&ended)?
    };
    Some(Run {
        key: format!("{}@{run}", or_text(it, "slug", "")),
        ended,
        reason: or_text(it, "end_reason", "-"),
    })
}

/// What one scan leaves: the ledger's new text and a journal line for each hold it starts.
#[derive(Debug, PartialEq)]
pub(crate) struct Scan {
    pub ledger: String,
    pub said: Vec<String>,
}

/// A file's mtime, and the end item_end reads for a run (the scan's two outside reads).
type Mtime<'a> = &'a dyn Fn(&str) -> Option<i64>;
type EndOf<'a> = &'a dyn Fn(&Value) -> Option<String>;

/// Ledger rows, `key` to `src\thold`, in first-seen order.
type Rows = Vec<(String, String)>;

/// The ledger as rows, last line of a key winning, and the rows still standing at `now`. A hold
/// that does not read as a number is kept, as the bash's failed test kept it.
fn standing(ledger: &str, now: i64) -> (Rows, Rows) {
    let (mut seen, mut keep) = (Rows::new(), Rows::new());
    for line in ledger.lines() {
        let mut f = line.splitn(3, '\t');
        let (key, src, hold) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        let row = format!("{src}\t{hold}");
        put(&mut seen, key, row.clone());
        if hold.trim().parse::<i64>().map_or(true, |h| h > now) {
            put(&mut keep, key, row);
        }
    }
    (seen, keep)
}

/// A new run's ledger row and the journal line of the hold it starts, by its own `end_reason`,
/// else by `end`; None when `end` cannot read it yet.
fn classify(map: &Value, it: &Value, run: &Run, end: EndOf) -> Option<(String, Option<String>)> {
    let agent = it.at("agent").text();
    let src = super::shell_text(map.at("harnesses").at(&agent).at("source"));
    let end = match run.reason.as_str() {
        "-" => end(it).unwrap_or_default(),
        r => r.to_string(),
    };
    if end.is_empty() {
        return None;
    }
    if end != "provider" {
        return Some((format!("{src}\t0"), None));
    }
    let hold = run.ended + hold_min(map, &agent) * 60;
    let slug = or_text(it, "slug", "");
    let until = clock::local_minute(hold).replace('T', " ");
    let said = format!(
        "provider hold: {slug} ended on a provider refusal, so {src} takes no start until {until}"
    );
    Some((format!("{src}\t{hold}"), Some(said)))
}

/// The scan over `items` (already `scanned`) at `now`: a hold still standing in `ledger` is kept
/// whatever the queue read says, so an unreadable queue never lifts one; a run the ledger already
/// knows is kept and not read again; a new run in the window is classified, and one `end` cannot
/// read is left for the next pass.
pub(crate) fn scan(
    ledger: &str,
    map: &Value,
    items: &[Value],
    now: i64,
    (win, mtime, end): (i64, Mtime, EndOf),
) -> Scan {
    let (seen, mut keep) = standing(ledger, now);
    let mut said = Vec::new();
    for it in items {
        let Some(run) = run_of(it, mtime).filter(|r| r.ended > now - win * 60) else {
            continue;
        };
        let known = seen
            .iter()
            .find(|(k, _)| *k == run.key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        put(&mut keep, &run.key, known.clone());
        if !known.is_empty() {
            continue;
        }
        if let Some((row, line)) = classify(map, it, &run, end) {
            put(&mut keep, &run.key, row);
            said.extend(line);
        }
    }
    let ledger = keep
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}\t{v}\n"))
        .collect();
    Scan { ledger, said }
}

/// The queue's runs the scan reads, through `list` (an agent-queue call): done since the window's
/// first day, in review, queued after a provider end or with a ladder stamp, and running with a
/// ladder stamp. A list that is not read adds nothing.
fn queue_runs(win: i64, now: i64, list: &dyn Fn(&[&str]) -> Vec<Value>) -> Vec<Value> {
    let since = clock::local_day(now - win * 60);
    let stamped = |it: &Value| !or_text(it, "ladder_provider_end", "").is_empty();
    let mut runs = list(&["list", "--json", "--state", "done", "--since", &since]);
    runs.extend(list(&["list", "--json", "--state", "review"]));
    runs.extend(
        list(&["list", "--json", "--state", "active"])
            .into_iter()
            .filter(|it| {
                it.at("state").as_str() == Some("queued")
                    && (it.at("end_reason").as_str() == Some("provider") || stamped(it))
            }),
    );
    runs.extend(
        list(&["list", "--json", "--state", "running"])
            .into_iter()
            .filter(stamped),
    );
    runs
}

fn mtime(path: &str) -> Option<i64> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    m.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

fn scan_op(c: &Call) -> Result<i32, String> {
    let file = c.word(0, "the ledger path")?;
    let paths = end_paths(c)?;
    scan_ledger(file, &paths, c.flag("--me").unwrap_or(""))
}

/// lib/pass.sh:645 `provider_hold_scan`'s work, the op's and a pass's (pass.rs): scan the runs of the last hold
/// window into the ledger at `file`, by the end records `paths` names, `me` this machine.
pub(crate) fn scan_ledger(file: &str, paths: &sys::EndPaths, me: &str) -> Result<i32, String> {
    let map = harness_map(&paths.harnesses);
    let Some(win) = window(&map) else {
        return Ok(0);
    };
    let now = clock::now();
    let list = |args: &[&str]| sys::queue_items(args).unwrap_or_default();
    let items: Vec<Value> = queue_runs(win, now, &list)
        .iter()
        .filter_map(|it| scanned(&map, it))
        .collect();
    let ledger = fleet_store::store::read_or_set_aside(std::path::Path::new(file))
        .ok_or_else(|| format!("provider-hold-scan: {file}: unreadable, left as it is"))?;
    let end = |it: &Value| item_end(it, paths, me);
    let out = scan(&ledger, &map, &items, now, (win, &mtime, &end));
    for line in &out.said {
        sys::logline(line);
    }
    let at = std::path::Path::new(file);
    at.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| agent_core::files::replace(at, &out.ledger))
        .map_err(|e| format!("provider-hold-scan: {file}: {e}"))?;
    Ok(0)
}

pub(crate) const OPS: &Ops = &[("provider-hold-scan", ITEM_END_FLAGS, 1, scan_op)];

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn map() -> Value {
        json::parse(concat!(
            r#"{"harnesses": {"go": {"launcher": "opencode", "source": "go", "provider_hold_min": 300},"#,
            r#""nim": {"launcher": "opencode", "source": "nim"}, "cx": {"launcher": "codex", "source": "cx"},"#,
            r#""claude": {}}}"#
        ))
        .unwrap()
    }

    fn item(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn iso(t: i64) -> String {
        clock::utc_z(t)
    }

    fn run_scan(ledger: &str, items: &[Value], end: Option<&str>) -> Scan {
        let m = map();
        let items: Vec<Value> = items.iter().filter_map(|it| scanned(&m, it)).collect();
        let end = |_: &Value| end.map(str::to_string);
        scan(
            ledger,
            &m,
            &items,
            NOW,
            (window(&m).unwrap(), &|_| None, &end),
        )
    }

    #[test]
    fn the_window_is_the_longest_hold_of_a_harness_with_a_source() {
        assert_eq!(window(&map()), Some(300));
        let m = item(r#"{"harnesses": {"a": {"source": "a"}, "b": {}}}"#);
        assert_eq!(window(&m), Some(DISPATCH_PROVIDER_HOLD_MIN));
        // NEGATIVE CONTROL: no harness with a source, or no map, is no window.
        assert_eq!(window(&item(r#"{"harnesses": {"b": {}}}"#)), None);
        assert_eq!(window(&Value::Null), None);
    }

    #[test]
    fn only_a_sourced_opencode_or_agy_run_is_scanned_and_a_trainee_stamp_reads_as_its_harness() {
        let m = map();
        assert!(scanned(&m, &item(r#"{"slug": "a", "agent": "go"}"#)).is_some());
        // NEGATIVE CONTROL: codex has a source but is no opencode or agy launch; claude has none; no agent is none.
        assert!(scanned(&m, &item(r#"{"slug": "a", "agent": "cx"}"#)).is_none());
        assert!(scanned(&m, &item(r#"{"slug": "a", "agent": "claude"}"#)).is_none());
        assert!(scanned(&m, &item(r#"{"slug": "a"}"#)).is_none());
        let it = scanned(&m, &item(r#"{"slug": "t", "agent": "claude", "trainee": "go:glm", "ladder_provider_end": "2027-01-15T08:00:00Z"}"#)).unwrap();
        assert_eq!(it.at("agent").as_str(), Some("go"));
        assert_eq!(it.at("end_reason").as_str(), Some("provider"));
        assert_eq!(it.at("scan_run").as_str(), Some("2027-01-15T08:00:00Z"));
    }

    #[test]
    fn a_provider_end_holds_its_source_for_the_harness_s_minutes_from_the_end_and_says_so_once() {
        let ended = NOW - 600;
        let it = item(&format!(
            r#"{{"slug": "oc", "agent": "go", "state": "done", "finished": "{}", "sessions": "ses_a ses_b"}}"#,
            iso(ended)
        ));
        let out = run_scan("", std::slice::from_ref(&it), Some("provider"));
        assert_eq!(out.ledger, format!("oc@ses_b\tgo\t{}\n", ended + 300 * 60));
        assert_eq!(out.said.len(), 1);
        assert!(out.said[0].starts_with(
            "provider hold: oc ended on a provider refusal, so go takes no start until "
        ));
        // A second scan reads the run once: the same row, no second line, and item_end is not asked.
        let again = run_scan(&out.ledger, &[it], None);
        assert_eq!(again.ledger, out.ledger);
        assert!(again.said.is_empty());
    }

    #[test]
    fn a_run_that_ended_on_its_own_holds_nothing_but_is_kept_and_an_unread_one_is_left_for_next_pass(
    ) {
        let it = item(&format!(
            r#"{{"slug": "s", "agent": "nim", "state": "done", "finished": "{}", "sessions": "ses_s"}}"#,
            iso(NOW - 60)
        ));
        assert_eq!(
            run_scan("", std::slice::from_ref(&it), Some("stop")).ledger,
            "s@ses_s\tnim\t0\n"
        );
        // NEGATIVE CONTROL: an end item_end cannot read writes no row, so the next pass asks again.
        assert_eq!(
            run_scan("", &[it], None),
            Scan {
                ledger: String::new(),
                said: vec![]
            }
        );
    }

    #[test]
    fn a_standing_hold_survives_an_empty_queue_read_and_a_lifted_one_or_a_run_past_the_window_goes()
    {
        let ledger = format!("gone\tgo\t{}\nold\tgo\t{}\n", NOW + 600, NOW - 60);
        assert_eq!(
            run_scan(&ledger, &[], None).ledger,
            format!("gone\tgo\t{}\n", NOW + 600)
        );
        // A run older than the window is not read, and its row goes once its hold is past.
        let it = item(&format!(
            r#"{{"slug": "o", "agent": "go", "state": "done", "finished": "{}", "end_reason": "provider"}}"#,
            iso(NOW - 301 * 60)
        ));
        assert_eq!(run_scan("", &[it], None).ledger, "");
    }

    #[test]
    fn a_requeued_run_ends_at_its_requeued_stamp_and_its_own_end_reason_needs_no_classifier() {
        let ended = NOW - 120;
        let it = item(&format!(
            r#"{{"slug": "q", "agent": "nim", "state": "queued", "requeued": "{}", "finished": "{}", "end_reason": "provider", "sessions": "ses_q"}}"#,
            iso(ended),
            iso(NOW - 99_999)
        ));
        let out = run_scan("", &[it], None);
        assert_eq!(
            out.ledger,
            format!(
                "q@ses_q\tnim\t{}\n",
                ended + DISPATCH_PROVIDER_HOLD_MIN * 60
            )
        );
    }

    #[test]
    fn a_ladder_stamp_is_the_run_and_its_end_and_a_run_with_no_session_is_dash() {
        let stamp = NOW - 60;
        let it = item(&format!(
            r#"{{"slug": "t", "agent": "claude", "trainee": "nim:x", "ladder_provider_end": "{}", "state": "done", "finished": "{}", "sessions": "ses_c"}}"#,
            iso(stamp),
            iso(NOW - 99_999)
        ));
        let out = run_scan("", &[it], None);
        let hold = stamp + DISPATCH_PROVIDER_HOLD_MIN * 60;
        assert_eq!(out.ledger, format!("t@{}\tnim\t{hold}\n", iso(stamp)));
        let it = item(&format!(
            r#"{{"slug": "n", "agent": "nim", "state": "done", "finished": "{}"}}"#,
            iso(NOW - 60)
        ));
        assert_eq!(run_scan("", &[it], Some("stop")).ledger, "n@-\tnim\t0\n");
        // NEGATIVE CONTROL: a stamp with no trainee is no ladder run; its own end and session count.
        let it = item(&format!(
            r#"{{"slug": "s", "agent": "nim", "ladder_provider_end": "{}", "state": "done", "finished": "{}", "sessions": "ses_s"}}"#,
            iso(NOW - 60),
            iso(NOW - 120)
        ));
        assert_eq!(
            run_scan("", &[it], Some("stop")).ledger,
            "s@ses_s\tnim\t0\n"
        );
    }

    #[test]
    fn a_hold_ending_now_is_lifted_and_a_run_ending_at_the_window_edge_is_not_read() {
        assert_eq!(run_scan(&format!("k\tgo\t{NOW}\n"), &[], None).ledger, "");
        let it = item(&format!(
            r#"{{"slug": "e", "agent": "go", "state": "done", "finished": "{}", "end_reason": "provider"}}"#,
            iso(NOW - 300 * 60)
        ));
        assert_eq!(run_scan("", std::slice::from_ref(&it), None).ledger, "");
        // NEGATIVE CONTROL: a second later it is in the window and held.
        let it = item(
            &it.to_json()
                .replace(&iso(NOW - 300 * 60), &iso(NOW - 300 * 60 + 1)),
        );
        assert_eq!(run_scan("", &[it], None).said.len(), 1);
    }

    #[test]
    fn the_queue_read_takes_done_since_the_window_s_day_review_and_only_stamped_or_provider_ends_of_the_rest(
    ) {
        let asked = std::cell::RefCell::new(Vec::new());
        let list = |args: &[&str]| {
            asked.borrow_mut().push(args.join(" "));
            let state = args[3];
            let rows = match state {
                "active" => vec![
                    r#"{"slug": "qp", "state": "queued", "end_reason": "provider"}"#,
                    r#"{"slug": "qs", "state": "queued", "ladder_provider_end": "x"}"#,
                    r#"{"slug": "qn", "state": "queued", "end_reason": "stop"}"#,
                    r#"{"slug": "pp", "state": "pending", "end_reason": "provider"}"#,
                ],
                "running" => vec![
                    r#"{"slug": "rs", "ladder_provider_end": "x"}"#,
                    r#"{"slug": "rn"}"#,
                ],
                _ => vec![],
            };
            let mut out: Vec<Value> = rows.into_iter().map(item).collect();
            if matches!(state, "done" | "review") {
                out.push(item(&format!(r#"{{"slug": "{state}"}}"#)));
            }
            out
        };
        let slugs: Vec<String> = queue_runs(2880, NOW, &list)
            .iter()
            .map(|it| it.at("slug").text())
            .collect();
        assert_eq!(slugs, ["done", "review", "qp", "qs", "rs"]);
        // A two-day window: its first day is two days back, whichever way the arithmetic slips.
        let since = clock::local_day(NOW - 2 * 86_400);
        assert_eq!(
            asked.borrow()[0],
            format!("list --json --state done --since {since}")
        );
    }

    #[test]
    fn a_file_s_mtime_is_its_epoch_and_a_missing_file_has_none() {
        let s = fleet_base::test_util::Scratch::new("provscan-mtime");
        let f = s.0.join("item.json");
        std::fs::write(&f, "{}").unwrap();
        let t = mtime(f.to_str().unwrap()).unwrap();
        assert!((clock::now() - t).abs() < 60, "{t}");
        assert_eq!(mtime(s.0.join("none").to_str().unwrap()), None);
    }
}
