//! The per-host intake ledger: every agent row a host added or filed on a board, one
//! `<host>/<local day>.jsonl` log a day under `p.intake_ledger` (`~/.agent/intake`, in the agent store,
//! which store-sync carries to every host). A day is kept as segments in `<host>/<local day>.d/`
//! ([`agent_core::seglog`]), so a sync commits a file of at most the cap, not the day's whole ledger
//! again; a one-file day from before that is still read. The chain event log is per machine, so `notes log` and
//! the daily note's Intake add the rows other hosts filed from here ([`elsewhere`]); without it the
//! workstation's record missed every row razer's inbox-triage filed (2026-12-07). It also keeps the
//! improvements `notes improve` wrote (no host's record held another's: 90 lines reached
//! `improvements.md` from 2026-12-08 on and `notes log` showed none, ar-8792) and the verdicts that
//! turned a proposal away, which the keyed outbox dedupe reads on every host. And it keeps the
//! dispatch steps ([`is_dispatch_step`]), which store-sync's pull feed hands to coord-watch
//! on every other host.

use crate::config::Profile;
use crate::ingest::{self, Event};
use agent_core::seglog;

/// The board an agent-lane intake event is about: where a row was added, or where triage filed or
/// joined it. Empty for any other event.
fn board_of(e: &Event) -> &str {
    match e.action.as_str() {
        "added" => &e.from,
        "filed" | "dup" => &e.to,
        _ => "",
    }
}

/// Whether `e` is an `improvement` event, which `notes improve` writes with no lane: the project
/// whose `improvements.md` took the line is in `to`. The daily Intake's `tally_intake` must keep
/// ignoring this action, or every host's improvements would read as inbox rows handled.
fn is_improvement(e: &Event) -> bool {
    e.action == "improvement" && !e.to.is_empty()
}

/// The chain steps ([`crate::ingest::Event::is_intake`] is false) a coordinator acts on that no
/// queue move carries: fleet-dispatch's starts, reaps, holds and skips (`dispatch`), its promotions
/// (`promote`), and the merges and settles (`land`). The `queue` stage's moves reach every host as
/// store-sync's own feed lines already.
const DISPATCH_STAGES: [&str; 3] = ["dispatch", "promote", "land"];

/// Whether `e` is a dispatch step ([`DISPATCH_STAGES`]). Only the writing host's record
/// holds one: the lease holder imports its workers' lines and no host imports the holder's, so a
/// coordinator on any other machine never saw a requeue, a reap, a hold or a failed land (ar-10587).
fn is_dispatch_step(e: &Event) -> bool {
    e.stage
        .as_deref()
        .is_some_and(|s| DISPATCH_STAGES.contains(&s))
}

/// The local days of ledger files a host keeps: `notes log --days 7` plus a day of zone skew.
pub(crate) const KEEP_DAYS: i64 = 8; // mechanism: covers a week's log read plus a day of zone skew

/// This host's ledger dir under `p.intake_ledger`: its short hostname. Only this host writes in it,
/// so the agent store's sync merges each host's files with no conflict; a host with no name gets
/// none, since two of them sharing one dir would conflict in the sync.
fn dir(p: &Profile) -> Option<std::path::PathBuf> {
    host().map(|h| p.intake_ledger.join(h))
}

/// This host's short hostname; none for a host with no name.
fn host() -> Option<&'static str> {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let host = HOST.get_or_init(|| {
        let h = crate::config::detect_hostname();
        h.split('.').next().unwrap_or_default().to_string()
    });
    (!host.is_empty()).then_some(host.as_str())
}

/// The ledger of `day` in a host's ledger dir: the log `<day>.jsonl`, whose segments are in `<day>.d/`.
fn day_log(dir: &std::path::Path, day: impl std::fmt::Display) -> std::path::PathBuf {
    dir.join(format!("{day}.jsonl"))
}

/// Append `e` to this host's ledger, the log `<host>/<local day>.jsonl`, when it is an agent row added or
/// filed on a board, an improvement kept in a project's `improvements.md`, or a verdict that turned
/// away a proposal an automated writer made
/// ([`crate::outbox::turns_away`], a line with its `#from/` tag: the person's own capture stays
/// off the synced store), or a dispatch step ([`is_dispatch_step`]). The keyed dedupe reads it ([`verdicts_elsewhere`]), so a row one host's
/// triage dropped is not proposed again from another (ar-8529). The first write of a day deletes this host's files past [`KEEP_DAYS`]. Best
/// effort, like [`ingest::record`], which calls it.
pub(crate) fn note(p: &Profile, e: &Event) {
    let row =
        (e.lane == "agent" && !board_of(e).is_empty()) || is_improvement(e) || is_dispatch_step(e);
    if !row && !(crate::outbox::turns_away(e) && e.text.contains("#from/")) {
        return;
    }
    let Some(dir) = dir(p) else {
        eprintln!("intake ledger not written: this host has no hostname");
        return;
    };
    let today = chrono::Local::now().date_naive();
    let path = day_log(&dir, today);
    let new_day = !path.exists() && !path.with_extension("d").exists();
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!("intake ledger not written ({}): {err}", dir.display());
        return;
    }
    let written = ingest::encode(e).and_then(|line| {
        seglog::Log::at(&path)?.append(host().unwrap_or_default(), line, seglog::cap_bytes())
    });
    if let Err(err) = written {
        eprintln!("intake ledger not written ({}): {err}", path.display());
    }
    if new_day {
        for (old, day) in files(&dir) {
            if day < today - chrono::Duration::days(KEEP_DAYS) {
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::remove_dir_all(old.with_extension("d"));
            }
        }
    }
}

/// The days of one host's ledger dir, each once with its log's one-file path (`<day>.jsonl`), whether
/// the day is that file, its `<day>.d/` segments, or both.
fn files(dir: &std::path::Path) -> Vec<(std::path::PathBuf, chrono::NaiveDate)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let days: std::collections::BTreeSet<_> = rd
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().into_string().ok()?;
            let stem = name
                .strip_suffix(".jsonl")
                .or_else(|| name.strip_suffix(".d"))?;
            chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()
        })
        .collect();
    days.into_iter().map(|d| (day_log(dir, d), d)).collect()
}

/// The local day `e` happened on, whatever zone its host stamped it in.
fn local_day(e: &Event) -> Option<chrono::NaiveDate> {
    chrono::DateTime::parse_from_rfc3339(&e.ts)
        .ok()
        .map(|t| t.with_timezone(&chrono::Local).date_naive())
}

/// The other hosts' ledger events whose local day is in `from..=to` and whose line `keep` takes.
/// A file is named by its writer's local day, so a day either side is read too and each event is
/// kept by its own stamp. Each comes with its ledger line ([`elsewhere`] says why).
fn others(
    p: &Profile,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
    keep: impl Fn(&str) -> bool,
) -> Vec<(String, Event)> {
    let Ok(hosts) = std::fs::read_dir(&p.intake_ledger) else {
        return vec![];
    };
    // A host with no name writes no ledger, so every dir is another host's.
    let mine = dir(p);
    let one = chrono::Duration::days(1);
    let mut out = vec![];
    for host in hosts.flatten().filter(|h| Some(h.path()) != mine) {
        for (path, day) in files(&host.path()) {
            if day < from - one || day > to + one {
                continue;
            }
            let text = seglog::Log::at(&path)
                .and_then(|log| log.read())
                .unwrap_or_default();
            out.extend(
                text.lines()
                    .filter(|l| keep(l))
                    .filter_map(|l| Some((l, serde_json::from_str::<Event>(l).ok()?)))
                    .filter(|(_, e)| local_day(e).is_some_and(|d| d >= from && d <= to))
                    .map(|(l, e)| (l.to_string(), e)),
            );
        }
    }
    out
}

/// The agent rows other hosts added or filed, and the improvements they kept, whose local day is in
/// `from..=to`, which this machine's chain event log never holds (it is per machine). `notes log`
/// adds them, so the intake record (Flow's intake hours, Log's Intake) counts the fleet's rows and
/// every line of `improvements.md`; this host's own are in its log already. The verdicts the ledger
/// keeps for the dedupe are not rows and stay out.
///
/// Each comes with its ledger line, so the caller can drop one this record already holds: a
/// worker's ledger line is the same line the lease holder's `notes ingest import` copies into this
/// record word for word, and counting both would show the row twice.
pub(crate) fn elsewhere(
    p: &Profile,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Vec<(String, Event)> {
    let mut rows = for_trace(p, from, to);
    rows.retain(|(_, e)| !board_of(e).is_empty() || is_improvement(e));
    rows
}

/// Every event the other hosts' ledgers keep whose local day is in `from..=to`, rows and verdicts
/// alike, for `notes log --trace`: a plan's `epic: new` proposal waits on triage's verdict, which
/// only the triager's record holds, so the trace reads it here on every machine (ar-8474).
pub(crate) fn for_trace(
    p: &Profile,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Vec<(String, Event)> {
    others(p, from, to, |_| true)
}

/// The verdicts that turned a proposal away ([`crate::outbox::turns_away`]) other hosts made whose
/// local day is in `from..=to`, for the keyed dedupe: this record holds only this host's own.
pub(crate) fn verdicts_elsewhere(
    p: &Profile,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Vec<Event> {
    others(p, from, to, |l| {
        l.contains("\"dropped\"") || l.contains("\"moved\"")
    })
    .into_iter()
    .map(|(_, e)| e)
    .filter(crate::outbox::turns_away)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `added` agent row on `board`, stamped `ts`, as a session's `notes ptask --owner agent add` records it.
    fn added(board: &str, text: &str, ts: &str) -> Event {
        let mut e = Event::new("added", board, "", text);
        e.lane = "agent".into();
        e.origin = Some("project-stage-check".into());
        e.ts = ts.into();
        e
    }

    /// Every line the host dir `dir` holds for `day`, from its segments and its one-file log alike.
    fn ledger_of(dir: &std::path::Path, day: impl std::fmt::Display) -> std::io::Result<String> {
        seglog::Log::at(&day_log(dir, day))?.read()
    }

    /// `events` as ledger JSONL.
    fn ledger_lines(events: &[Event]) -> String {
        events
            .iter()
            .map(|e| serde_json::to_string(e).unwrap() + "\n")
            .collect()
    }

    #[test]
    fn the_log_adds_the_rows_other_hosts_admitted_and_not_this_hosts_twice() {
        let dir = std::env::temp_dir().join(format!("gate-ledger-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let now = chrono::Local::now();
        let today = now.date_naive();
        // This host files one row: its record and its own ledger both hold it.
        ingest::record(&p, &added("gungan", "chore(ci): mine", &now.to_rfc3339()));
        // Another host (razer-laptop runs inbox-triage, 2026-12-07) admitted one more, stamped in
        // UTC in a file named by its UTC day, plus one row yesterday.
        let other = p.intake_ledger.join("log-other-host");
        std::fs::create_dir_all(&other).unwrap();
        let utc = now.with_timezone(&chrono::Utc);
        let theirs = [added("gungan", "chore(ci): theirs", &utc.to_rfc3339())];
        let named = other.join(format!("{}.jsonl", utc.date_naive()));
        std::fs::write(named, ledger_lines(&theirs)).unwrap();
        let yesterday = now - chrono::Duration::days(1);
        let old = [added("gungan", "chore(ci): old", &yesterday.to_rfc3339())];
        let named = other.join(format!("{}.jsonl", yesterday.date_naive()));
        std::fs::write(named, ledger_lines(&old)).unwrap();
        let found = elsewhere(&p, today, today);
        assert_eq!(found.len(), 1, "only the other host's row today: {found:?}");
        assert!(found[0].1.text.contains("theirs"));
        // NEGATIVE CONTROL: this machine's record alone misses their row (the bug).
        let local = ingest::on_day(&p, &now.format("%Y-%m-%d").to_string());
        assert!(!local.iter().any(|e| e.text.contains("theirs")));
        let (logged, _) = ingest::log_events(&p, None, Some(1));
        let texts: Vec<&str> = logged.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            texts.iter().filter(|t| t.contains("mine")).count(),
            1,
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t.contains("theirs")), "{texts:?}");
        // Once `import` has copied their line into this record, it is held once, not twice.
        ingest::import(&p, &ledger_lines(&theirs)).unwrap();
        let (logged, _) = ingest::log_events(&p, None, Some(1));
        let held = |t: &str| logged.iter().filter(|e| e.text.contains(t)).count();
        assert_eq!((held("mine"), held("theirs")), (1, 1), "{logged:?}");
        let day = ingest::fleet_day(&p, &today.to_string());
        assert_eq!(day.iter().filter(|e| e.text.contains("theirs")).count(), 1);
        // `--days 0` still reads nothing, theirs included.
        assert!(ingest::log_events(&p, None, Some(0)).0.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_improvement_kept_on_another_host_reaches_this_hosts_log_once() {
        // ar-8792: 90 lines reached a project's improvements.md from another host and `notes log
        // --action improvement` here showed none, since only that host's record held the event.
        let base = std::env::temp_dir().join(format!("ledger-improve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let here = crate::config::test_profile(base.join("here").to_str().unwrap());
        let writer = crate::config::test_profile(base.join("writer").to_str().unwrap());
        let mut kept = Event::new("improvement", "", "demo", "chore(x): a nicety");
        kept.why = Some("intake gate".into());
        ingest::record(&writer, &kept);
        // An improvement with no project names no file, so it is no line of any improvements.md.
        ingest::record(
            &writer,
            &Event::new("improvement", "", "", "chore(x): no project"),
        );
        let today = chrono::Local::now().date_naive();
        let ledger = ledger_of(&super::dir(&writer).unwrap(), today);
        assert_eq!(ledger.unwrap().lines().count(), 1);
        // The agent store's sync: the writer's ledger dir lands beside this host's.
        std::fs::create_dir_all(&here.intake_ledger).unwrap();
        #[allow(
            clippy::disallowed_methods,
            reason = "a real move: the writer's ledger dir beside this host's, as the store sync lands it"
        )]
        std::fs::rename(
            super::dir(&writer).unwrap(),
            here.intake_ledger.join("writer-host"),
        )
        .unwrap();
        // NEGATIVE CONTROL: this machine's record alone holds none (the bug).
        assert!(ingest::all(&here).is_empty());
        let (logged, _) = ingest::log_events(&here, None, Some(1));
        let got: Vec<_> = logged
            .iter()
            .filter(|e| e.action == "improvement")
            .collect();
        assert_eq!(got.len(), 1, "{logged:?}");
        assert_eq!(
            (got[0].to.as_str(), got[0].why.as_deref()),
            ("demo", Some("intake gate"))
        );
        // Once `import` has copied the line into this record, it is held once, not twice.
        let theirs: String = std::fs::read_to_string(ingest::path(&writer))
            .unwrap()
            .lines()
            .filter(|l| l.contains("a nicety"))
            .map(|l| format!("{l}\n"))
            .collect();
        ingest::import(&here, &theirs).unwrap();
        let (logged, _) = ingest::log_events(&here, None, Some(1));
        assert_eq!(
            logged.iter().filter(|e| e.action == "improvement").count(),
            1
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_verdict_that_turned_a_proposal_away_is_ledgered_and_other_events_are_not() {
        let dir = std::env::temp_dir().join(format!("gate-ledger-turned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let line = "#from/x check(watch): bench-stale tripped since 2026-12-08";
        let mut edited = Event::new("dropped", "outbox", "", line);
        edited.why = Some(crate::outbox::PUT_WHY.into());
        let mut inboxed = Event::new("moved", "outbox", "scratch", line);
        inboxed.why = Some(crate::outbox::INBOXED_WHY.into());
        let mut triaged = inboxed.clone();
        triaged.why = Some("#p: tag".into());
        // NEGATIVE CONTROLS: a page edit's drop, a triage move, an outbox add and the person's own
        // capture (no `#from/` writer) are no verdict the fleet reads.
        let own = Event::new("dropped", "outbox", "", "buy milk #p:home");
        for e in [
            &edited,
            &triaged,
            &own,
            &Event::new("added", "outbox", "", line),
        ] {
            note(&p, e);
        }
        assert!(!super::dir(&p).unwrap().exists());
        note(&p, &Event::new("dropped", "outbox", "", line));
        note(&p, &inboxed);
        let day = chrono::Local::now().date_naive();
        let kept = ledger_of(&super::dir(&p).unwrap(), day);
        assert_eq!(kept.unwrap().lines().count(), 2);
        // Another host's ledger: the log's reader takes rows, never these verdicts.
        let theirs = p.intake_ledger.join("other-host");
        std::fs::create_dir_all(&theirs).unwrap();
        let both = [added(
            "gungan",
            "chore(ci): row",
            &chrono::Local::now().to_rfc3339(),
        )]
        .into_iter()
        .chain([Event::new("dropped", "outbox", "", line)]);
        let both: Vec<Event> = both.collect();
        std::fs::write(theirs.join(format!("{day}.jsonl")), ledger_lines(&both)).unwrap();
        let rows = elsewhere(&p, day, day);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(verdicts_elsewhere(&p, day, day).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_epic_proposal_dropped_on_one_host_reads_dropped_in_anothers_trace_not_pending() {
        // ar-8474: a plan approved here proposed its epic (the outbox line, in this record); the
        // triage host dropped it, and only its own record held the drop, so here it read pending.
        let base = std::env::temp_dir().join(format!("ledger-trace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let here = crate::config::test_profile(base.join("here").to_str().unwrap());
        let triager = crate::config::test_profile(base.join("triager").to_str().unwrap());
        let tag = "#plan/my-plan";
        let proposal = format!("#p:ui #from/ab12 epic(ui): a lobby {tag}");
        ingest::record(&here, &Event::new("added", "outbox", "", &proposal));
        let mut dropped = Event::new("dropped", "outbox", "", &proposal);
        dropped.why = Some("not one outcome".into());
        ingest::record(&triager, &dropped);
        // This host's own dropped epic is in its record and its own ledger: read once, not twice.
        let mine = "#p:ui #from/cd34 epic(ui): a shop #plan/mine";
        ingest::record(&here, &Event::new("dropped", "outbox", "", mine));
        assert_eq!(ingest::trace_events(&here, "#plan/mine").len(), 1);
        // The agent store's sync: the triager's ledger dir lands beside this host's.
        std::fs::create_dir_all(&here.intake_ledger).unwrap();
        let theirs = here.intake_ledger.join("triage-host");
        #[allow(
            clippy::disallowed_methods,
            reason = "a real move: the triager's ledger dir beside this host's, as the store sync lands it"
        )]
        std::fs::rename(super::dir(&triager).unwrap(), &theirs).unwrap();
        // NEGATIVE CONTROL: this machine's record alone holds only the proposal (the bug: pending).
        let local: Vec<_> = ingest::all(&here)
            .into_iter()
            .filter(|e| e.text.contains(tag))
            .map(|e| e.action)
            .collect();
        assert_eq!(local, ["added"]);
        let traced = ingest::trace_events(&here, tag);
        let seen: Vec<(&str, &str)> = traced
            .iter()
            .map(|e| (e.action.as_str(), e.text.as_str()))
            .collect();
        assert_eq!(
            seen,
            [("added", proposal.as_str()), ("dropped", proposal.as_str())],
            "{traced:?}"
        );
        assert_eq!(traced[1].why.as_deref(), Some("not one outcome"));
        // The log's reader still takes only rows: the drop is no row another host admitted.
        let today = chrono::Local::now().date_naive();
        assert!(elsewhere(&here, today, today).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_dispatch_step_is_ledgered_and_stays_out_of_the_logs_rows() {
        // ar-10587: a reap's requeue on the lease holder reached only its own record, so a
        // coordinator on another machine never woke on it.
        let dir = std::env::temp_dir().join(format!("gate-ledger-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let step = |stage: &str, action: &str| {
            let mut e = Event::new(action, "game", "", "PR green with nobody on it");
            e.stage = Some(stage.into());
            e.item = Some("fix-crash".into());
            e
        };
        // NEGATIVE CONTROL: an agent-queue write and a row write are no dispatch step this keeps.
        note(&p, &step("queue", "item-moved"));
        note(&p, &step("backlog", "started"));
        assert!(!super::dir(&p).unwrap().exists());
        for (stage, action) in [
            ("dispatch", "requeued"),
            ("dispatch", "parked"),
            ("promote", "promoted"),
            ("land", "land-failed"),
        ] {
            note(&p, &step(stage, action));
        }
        let day = chrono::Local::now().date_naive();
        let kept = ledger_of(&super::dir(&p).unwrap(), day).unwrap();
        assert_eq!(kept.lines().count(), 4, "{kept}");
        // On another host it is no row that host's log counts as admitted.
        let theirs = p.intake_ledger.join("holder-host");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join(format!("{day}.jsonl")), &kept).unwrap();
        assert!(elsewhere(&p, day, day).is_empty());
        assert_eq!(for_trace(&p, day, day).len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_ledger_day_deletes_only_this_hosts_files_past_the_days_kept() {
        let dir = std::env::temp_dir().join(format!("gate-ledger-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let mine = super::dir(&p).unwrap();
        std::fs::create_dir_all(&mine).unwrap();
        let today = chrono::Local::now().date_naive();
        let day = |back: i64| format!("{}.jsonl", today - chrono::Duration::days(back));
        for name in [day(KEEP_DAYS), day(KEEP_DAYS + 1), "notes.txt".into()] {
            std::fs::write(mine.join(name), "").unwrap();
        }
        // A day kept as segments is pruned as a whole, its directory too.
        let segs = |back: i64| mine.join(format!("{}.d", today - chrono::Duration::days(back)));
        for back in [KEEP_DAYS, KEEP_DAYS + 1] {
            std::fs::create_dir_all(segs(back)).unwrap();
            std::fs::write(segs(back).join("live-h.jsonl"), "{}\n").unwrap();
        }
        note(
            &p,
            &added(
                "gungan",
                "chore(ci): one",
                &chrono::Local::now().to_rfc3339(),
            ),
        );
        assert!(segs(0).exists());
        assert!(!mine.join(day(0)).exists());
        assert!(mine.join(day(KEEP_DAYS)).exists());
        assert!(!mine.join(day(KEEP_DAYS + 1)).exists());
        assert!(segs(KEEP_DAYS).exists());
        assert!(!segs(KEEP_DAYS + 1).exists());
        assert!(mine.join("notes.txt").exists());
        // NEGATIVE CONTROL: a human-lane row and an event on no board are not ledgered.
        let mut human = added(
            "gungan",
            "chore(ci): theirs",
            &chrono::Local::now().to_rfc3339(),
        );
        human.lane = "human".into();
        note(&p, &human);
        let mut left = added(
            "gungan",
            "chore(ci): two",
            &chrono::Local::now().to_rfc3339(),
        );
        left.action = "left".into();
        note(&p, &left);
        let kept = ledger_of(&mine, today).unwrap();
        assert_eq!(kept.lines().count(), 1, "{kept}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_day_read_across_segments_and_a_one_file_day_gives_every_line_and_the_writer_seals_at_the_cap(
    ) {
        let dir = std::env::temp_dir().join(format!("gate-ledger-seg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let mine = super::dir(&p).unwrap();
        let today = chrono::Local::now().date_naive();
        let now = chrono::Local::now().to_rfc3339();
        // The writer appends to its live segment, and the segments it sealed keep reading.
        std::fs::create_dir_all(&mine).unwrap();
        let log = seglog::Log::at(&day_log(&mine, today)).unwrap();
        let line = ingest::encode(&added("gungan", "chore(ci): one", &now)).unwrap();
        log.append("h", &line, 1).unwrap();
        log.append("h", &line, 1).unwrap();
        note(&p, &added("gungan", "chore(ci): two", &now));
        let names: Vec<_> = std::fs::read_dir(day_log(&mine, today).with_extension("d"))
            .unwrap()
            .flatten()
            .map(|f| f.file_name().into_string().unwrap())
            .collect();
        assert!(names.len() >= 2, "{names:?}");
        assert!(
            !day_log(&mine, today).exists(),
            "no one-file log is written"
        );
        assert_eq!(ledger_of(&mine, today).unwrap().lines().count(), 3);
        // Another host's day as segments and a day still one file both reach this host's reader.
        let other = p.intake_ledger.join("seg-other-host");
        std::fs::create_dir_all(&other).unwrap();
        let seg = seglog::Log::at(&day_log(&other, today)).unwrap();
        seg.append(
            "seg-other-host",
            ledger_lines(&[added("gungan", "chore(ci): theirs", &now)]),
            1 << 20,
        )
        .unwrap();
        let old = p.intake_ledger.join("old-other-host");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(
            day_log(&old, today),
            ledger_lines(&[added("gungan", "chore(ci): older", &now)]),
        )
        .unwrap();
        let got: Vec<String> = elsewhere(&p, today, today)
            .iter()
            .map(|(_, e)| e.text.clone())
            .collect();
        assert!(got.contains(&"chore(ci): theirs".to_string()), "{got:?}");
        assert!(got.contains(&"chore(ci): older".to_string()), "{got:?}");
        // NEGATIVE CONTROL: this host's own segments are not read as another host's.
        assert!(!got.iter().any(|t| t == "chore(ci): two"), "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
