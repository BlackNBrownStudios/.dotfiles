//! Intake is new wants only (the human, 2026-12-06: "I only want the clean necessary rows to come
//! in for now"). The project `## Inbox` (the human's lines) and the outbox (a session's follow-ups
//! and improvements) are its one front door, and the daily cap and the per-project pause are the
//! valve on that door ([`cap_refusal`]); a row held there waits, nothing is lost. These are not intake and
//! pass the valve, each by its row of admission.json (`notes-cap-*`):
//! - the person's own words (`--want` on a human channel, a person at a terminal);
//! - a fault happening now: a `#why/` at level urgent (`notes-cap-urgent`, [`urgent_in`]); a `#why/`
//!   at high still waits;
//! - a split or rewrite of a row already on the board (`ptask split`, `notes-cap-split`);
//! - a plan's phases and a story row (`Writer::capped`).
//!
//! The evidence gate (QUEUE.md "Admission"): on a gated project (`intake_gated` in the notes
//! config, every board by default) a session's row enters the board only as critical work (an
//! evidenced fault), a plan phase or the person's ask. The write carries the person's want
//! (`--want` on a human channel; `ask` and `outbox` are the fleet's own and are no ask), or the row
//! a `#why/<slug>` whose reason is urgent or high in `priority-reasons.tsv` (a red, an outage, a
//! runtime fault that happens now or recurs), or the row is health work as
//! `notes improve --check` judges it (`improve::health_of`, which `notes improve` itself refuses).
//! Anything else is an improvement, kept by `notes improve`, never a row dispatch can pick. A plan's
//! phases come through `agent-queue add --plan` and wait in the outbox carrying `#origin/plan`
//! while inbox-triage reads it, or file at once while it is off; either way they pass by that origin.
//!
//! Every skip is a row of `admission.json` ([`crate::admission`]), named by id where the code would
//! skip, and a row that is absent or inactive is no skip: the want, an epic, health work, the reason
//! list, a plan phase's split pass ([`split_admits`]; ar-5824), a verify pass's gap under its epic
//! ([`verify_gap`]; ar-6520), both through [`pass_admits`] on either filing door, fleet-dispatch's
//! verify row of a landed epic ([`verify_check`]; ar-7586), a plan's phase or story row (by its
//! carried origin) and the person at a terminal each have one.
//! The table says who, trigger and why; this file holds only the mechanism.
//!
//! The daily cap (the setting `intake.daily_cap`) is a separate test from the evidence gate above,
//! on every row the gate admits and every writer the gate never asks, and on every project's agent
//! board, gated or not: a board takes at most that many new agent rows a local day, whoever filed
//! them on whichever host, and 0 takes none. The count reads every host's intake ledger
//! (`~/.agent/intake/<host>/<day>.jsonl`, [`ledger_note`]), which the agent store syncs: the chain
//! event log is this machine's own, and a count of it let each host admit a full cap a board a day
//! (ar-7571). The ledger also keeps each dropped epic proposal, the verdict a plan's `epic: new`
//! line waits on, so `notes log --trace` reads it on every machine (ar-8474). A project paused for
//! intake (`#intake/paused`, set on the Projects tab or by `notes projects --intake`) is that cap
//! at 0 for its one board. No fleet-wide hold closes every board
//! (the human, 2026-12-07: "there should be no intake hold"); stopping intake everywhere is the inbox
//! runners' `ENABLED`. The count leaves out an epic and a `--dup`. An urgent row or a split the pause or
//! cap would have refused is logged as a [`PASSED`] event, so the count of passes is read from the record.

use crate::admission::{self, Table};
use crate::config::Profile;
use crate::ingest::{self, Event};
use crate::reasons::{self, Reason};
use anyhow::Result;

/// What `ptask add` and `ptask file` exit with when the gate refuses a row: nothing was written,
/// and the reason is on stderr. `agentctl-inbox-triage` keeps a gate refusal as an improvement and
/// holds a line past the daily cap in its inbox until the board has room.
pub const EXIT_GATED: i32 = 6;

/// The reason levels that admit a row: the evidenced ones.
const ADMITS: [&str; 2] = ["urgent", "high"];

/// The reason a wanted row carries, which a session may not give itself.
const ASKED: &str = "requested";

/// The urgent reason a verify pass gives a row already on the board with `ptask tag --why` (a fault
/// pulled forward because it blocks landing or dispatch, answers a live red, or is a small fix;
/// ar-6307). It is no red or outage: a new row carrying it is refused, and it passes no cap.
const RANKED: &str = "quick-fault";

/// The words every gate refusal carries. The shell tells a gate refusal from a cap refusal (both
/// exit 6) by them: inbox-triage `route.sh` `file_routed`, `scout-row.sh`, `agentctl-docs-cleanup`
/// and `agentctl-inbox-plan`. Change them only with those readers.
pub(crate) const GATE_MARK: &str = "takes a session's row only as an evidenced fault";

/// Why `row` may not enter `project`'s board, or None when it may. `project` is the canonical
/// name (the project's directory); `want` is the `--want` channel on this write, the only form the
/// person's ask takes, since a `#requested` a session typed into its own row is no ask.
pub(crate) fn refusal(project: &str, row: &str, want: Option<&str>) -> Result<Option<String>> {
    if !crate::config::gated_in(&crate::config::intake_gated(), project) {
        return Ok(None);
    }
    Ok(refusal_in(
        admission::table(),
        &reasons::load()?,
        project,
        row,
        want,
    ))
}

/// Whether `want` is the person's ask, which row `id` of `t` lets past a check: a human channel
/// ([`projects::human_channel`]). The machine channels (`ask`, `outbox`) are the fleet's own words
/// and pass nothing.
fn asked(t: &Table, id: &str, want: Option<&str>) -> bool {
    want.is_some_and(crate::projects::human_channel) && t.on(id)
}

fn refusal_in(
    t: &Table,
    all: &[Reason],
    project: &str,
    row: &str,
    want: Option<&str>,
) -> Option<String> {
    // Health work is refused by `notes improve` (exit 3), so the board is its only home.
    if asked(t, admission::GATE_WANT, want)
        || (t.on(admission::GATE_EPIC) && crate::epics::is_epic(row))
        || (t.on(admission::GATE_HEALTH) && crate::improve::health_of(row).is_some())
    {
        return None;
    }
    // Only critical work: a reason at urgent or high. The human, 2026-12-08: everything below goes
    // to improvements, source-of-truth work too (it was admitted at any level, delightful-leaf P4).
    let evidence =
        |r: &&Reason| ADMITS.contains(&r.priority.as_str()) && r.slug != ASKED && r.slug != RANKED;
    let admitting: Vec<&str> = all
        .iter()
        .filter(|r| t.on(admission::GATE_WHY) && evidence(r))
        .map(|r| r.slug.as_str())
        .collect();
    let why = match reasons::slug_of(row) {
        Some(s) if admitting.contains(&s.as_str()) => return None,
        Some(s) => format!("its reason #why/{s} is not critical (urgent or high)"),
        None => "it names no reason".into(),
    };
    Some(format!(
        "{project} {GATE_MARK} at urgent or high (critical work), a plan phase or the person's ask (QUEUE.md \"Admission\"), and {why}: give the reason that names its evidence (--why {}), file a phase with `agent-queue add --plan`, pass the person's ask with --want, or keep it with `notes improve {project} -- \"<text>\"`, so nothing was added",
        admitting.join("|")
    ))
}

/// The reasons a plan phase's split is admitted at below high: its passes are the phase's own fault
/// or epic work, never a feature or polish the session thought of on the way (ar-5824 review).
const SPLIT: [&str; 2] = ["fault", "epic-turn"];

/// Whether the gate's refusal of `row` is lifted by the pass it comes from: a plan phase's split
/// ([`split_admits`]) or a verify pass's gap under its epic ([`verify_gap`]). `from` is the queue
/// item the row came from: an outbox line's `#from/` when triage files it, or the writer itself
/// when it files its own row while inbox-triage is off (ar-7321), so both doors admit one set of
/// rows (ar-6520: the self-filing door had neither, and refused every verify gap).
pub(crate) fn pass_admits(p: &Profile, from: Option<&str>, row: &str) -> bool {
    let from = from.map(str::to_lowercase);
    from.is_some_and(|f| split_admits(p, &f, row) || verify_gap(p, &f, row))
}

/// Whether `row`, from item `from`, is a pass of a plan phase the gate admits: its reason is one
/// of [`SPLIT`] and `from` is a plan phase ([`plan_phase`]).
fn split_admits(p: &Profile, from: &str, row: &str) -> bool {
    admission::exempt(admission::GATE_SPLIT) && split_reason(row) && plan_phase(p, from)
}

/// Whether `row`'s `#why/` is one of [`SPLIT`].
fn split_reason(row: &str) -> bool {
    reasons::slug_of(row).is_some_and(|s| SPLIT.contains(&s.as_str()))
}

/// Whether item `from` is a plan phase: it names a row a plan filed (`agent-queue add --plan`,
/// recorded `added` with origin `plan`, or `filed` with it when its line waited in the outbox as
/// `#origin/plan`). A follow-up from any other item is not. The tie is the record's, not the phase
/// row's state: the phase's session often lands before the sweep files its split.
fn plan_phase(p: &Profile, from: &str) -> bool {
    let mark = format!("\"origin\":\"{}\"", crate::project_tasks::ORIGIN_PLAN);
    phase_of(&ingest::matching(p, |l| l.contains(&mark)), from)
}

/// Whether `events` hold the `added` or `filed` event of row `id` with origin `plan`.
fn phase_of(events: &[Event], id: &str) -> bool {
    events.iter().any(|e| {
        (e.action == "added" || e.action == "filed")
            && e.origin.as_deref() == Some(crate::project_tasks::ORIGIN_PLAN)
            && e.id.as_deref().is_some_and(|i| i.eq_ignore_ascii_case(id))
    })
}

/// Whether `row`, from item `from`, is a gap a verify pass found in the epic it checks: `from` is a
/// `check(epics): verify <epic>` item in the record ([`verified_epic`]; fleet-dispatch
/// reconcile_epics) and `row` sits under that epic (`#of/<epic>`). The gate admits it as a plan
/// phase's pass and `notes improve` refuses it: a gap kept as an improvement leaves its epic with
/// every leaf landed and its verify slug spent, so nothing ever checks it again (ar-6520: 33 gaps
/// of 13 passes went to improvements, 14 epics stuck).
fn verify_gap(p: &Profile, from: &str, row: &str) -> bool {
    admission::exempt(admission::GATE_VERIFY_GAP)
        && verify_epic_from(p, from).is_some_and(|epic| under_epic(row, &epic))
}

/// Whether `row` is a verify gap the gate admits ([`verify_gap`]), its item read from the
/// `#from/<item>` of `line`: `notes improve` refuses exactly that, so a line is never refused by both.
pub(crate) fn verify_gap_of(p: &Profile, line: &str, row: &str) -> bool {
    crate::project_tasks::origin_item(line)
        .is_some_and(|from| verify_gap(p, &from.to_lowercase(), row))
}

/// The epic item `from` verifies ([`verified_epic`]), else None.
fn verify_epic_from(p: &Profile, from: &str) -> Option<String> {
    let mark = format!("\"item\":\"{from}\"");
    verified_epic(&ingest::matching(p, |l| l.contains(&mark)), from)
}

/// The epic queue item `item` verifies, from its `check(epics): verify <epic> ...` text in the
/// record (agent-queue's `item-added`), lower-cased; None for any other item.
fn verified_epic(events: &[Event], item: &str) -> Option<String> {
    events
        .iter()
        .filter(|e| {
            e.item
                .as_deref()
                .is_some_and(|i| i.eq_ignore_ascii_case(item))
        })
        .find_map(|e| checked_epic(&e.text))
}

/// The epic a `check(epics): verify <epic> ...` text ([`crate::epics::is_epic_check`]) names,
/// lower-cased; None for any other text.
fn checked_epic(text: &str) -> Option<String> {
    if !crate::epics::is_epic_check(text) {
        return None;
    }
    let mut words = text.split_whitespace().skip_while(|w| *w != "verify");
    words.next()?;
    words.next().map(str::to_lowercase)
}

/// Whether `row` is the verify of the epic it sits under: `check(epics): verify <epic> ...` with
/// `#of/<epic>`, the story row of the verify item fleet-dispatch's reconcile_epics queues for a
/// landed epic. The gate admits it from that runner alone (`Writer::verifies_epic`), and the daily
/// cap still holds it (ask TCxbia, keep-cap): refused at the gate, no agent-runtime epic got a
/// verify after 2026-12-02 and landed_unverified only grew (ar-7586).
pub(crate) fn verify_check(row: &str) -> bool {
    checked_epic(row).is_some_and(|epic| under_epic(row, &epic))
}

/// Whether `row` carries `#of/<epic>`.
fn under_epic(row: &str, epic: &str) -> bool {
    crate::md::find_hashtags(row)
        .iter()
        .any(|t| t.strip_prefix("of/") == Some(epic))
}

/// The record's action for a row the cap turned away, which `notes ingest cap` and fleet-bench's
/// churn KPIs count. Not `refused`: the inbox page lists those for the person, and a row held by the
/// cap is no ask of theirs.
pub const CAPPED: &str = "capped";

/// The board an agent-lane intake event is about: where a row was added or capped, or where triage
/// filed it. Empty for any other event.
fn board_of(e: &Event) -> &str {
    match e.action.as_str() {
        "added" | CAPPED => &e.from,
        "filed" | "dup" => &e.to,
        _ => "",
    }
}

/// Whether `e` is a new agent row the cap counts against `project`: a row a session or a machine
/// filer put on the board (`added`) or inbox-triage filed from the outbox (`filed`). Left out, as
/// work already on the board and each by its row of admission.json: a story row (the board's copy
/// of an item already started, `ingest::ORIGIN_STORY`), a plan's phase (`project_tasks::ORIGIN_PLAN`),
/// the person's own add (no origin, writer `human`) and a `--want` on a human channel, an epic, and
/// a `dup`, which joins an open row and so is no new one.
pub(crate) fn counts_toward_cap(e: &Event, project: &str) -> bool {
    counts_in(admission::table(), e, project)
}

fn counts_in(t: &Table, e: &Event, project: &str) -> bool {
    let on_board = match e.action.as_str() {
        "added" => e.from == project,
        "filed" => e.to == project,
        "dup" => e.to == project && !t.on(admission::CAP_DUP),
        _ => false,
    };
    on_board
        && e.lane == "agent"
        && !e
            .want
            .as_deref()
            .is_some_and(|w| asked(t, admission::CAP_WANT, Some(w)))
        && !(e.origin.as_deref() == Some(ingest::ORIGIN_STORY) && t.on(admission::CAP_STORY))
        && !(e.origin.as_deref() == Some(crate::project_tasks::ORIGIN_PLAN)
            && t.on(admission::CAP_PLAN))
        && !(e.origin.is_none() && e.by == "human" && t.on(admission::CAP_PERSON))
        && !(t.on(admission::CAP_EPIC) && crate::epics::is_epic(&e.text))
}

/// New agent rows `events` count against `project`.
fn admitted<'a>(events: impl IntoIterator<Item = &'a Event>, project: &str) -> usize {
    events
        .into_iter()
        .filter(|e| counts_toward_cap(e, project))
        .count()
}

/// The local days of ledger files a host keeps: `notes ingest cap` reads up to a week.
pub(crate) const LEDGER_KEEP_DAYS: i64 = 8; // mechanism: covers notes ingest cap's week plus a day of zone skew

/// This host's ledger dir under `p.intake_ledger`: its short hostname. Only this host writes in it,
/// so the agent store's sync merges each host's files with no conflict; a host with no name gets
/// none, since two of them sharing one dir would conflict in the sync.
fn ledger_dir(p: &Profile) -> Option<std::path::PathBuf> {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let host = HOST.get_or_init(|| {
        let h = crate::config::detect_hostname();
        h.split('.').next().unwrap_or_default().to_string()
    });
    (!host.is_empty()).then(|| p.intake_ledger.join(host))
}

/// Append `e` to this host's intake ledger, `<host>/<local day>.jsonl`, when it is an agent row
/// added or filed on a board: the cap reads every host's ledger ([`ledger_events`]) and applies its
/// rules there ([`counts_toward_cap`]), so a board's count is the fleet's, not this machine's. The
/// chain event log is per machine, and with each host counting only its own rows every host admitted
/// a full cap a board a day (ar-7571). A dropped epic proposal is kept too ([`dropped_epic`]). The
/// first write of a day deletes this host's files past [`LEDGER_KEEP_DAYS`]. Best effort, like
/// [`ingest::record`], which calls it.
pub(crate) fn ledger_note(p: &Profile, e: &Event) {
    let row = e.lane == "agent" && e.action != CAPPED && !board_of(e).is_empty();
    if !row && !dropped_epic(e) {
        return;
    }
    let Some(dir) = ledger_dir(p) else {
        eprintln!("intake ledger not written: this host has no hostname");
        return;
    };
    let today = chrono::Local::now().date_naive();
    let path = dir.join(format!("{today}.jsonl"));
    let new_day = !path.exists();
    if let Err(err) = ingest::append(&path, e) {
        eprintln!("intake ledger not written ({}): {err}", path.display());
    }
    if new_day {
        for (old, day) in ledger_files(&dir) {
            if day < today - chrono::Duration::days(LEDGER_KEEP_DAYS) {
                let _ = std::fs::remove_file(old);
            }
        }
    }
}

/// Whether `e` is an epic proposal intake dropped: triage's skip or improvement of an `epic(...)`
/// line (`notes outbox drop`, `ptask --exact file --skip`), an intake event with no row id. It is
/// the only record of that verdict, and a plan waiting on its `epic: new` proposal reads it from
/// `notes log --trace` on whichever machine the plan is queued from, so it goes where every machine
/// reads it (ar-8474). An epic row dropped from a board (a backlog event with its id) is not one:
/// the board already says so. The cap never counts it ([`counts_toward_cap`] takes only rows put
/// on a board).
fn dropped_epic(e: &Event) -> bool {
    e.action == "dropped"
        && e.id.is_none()
        && e.stage.as_deref() == Some("intake")
        && crate::epics::is_epic(&e.text)
}

/// The `<day>.jsonl` files of one host's ledger dir, with their day.
fn ledger_files(dir: &std::path::Path) -> Vec<(std::path::PathBuf, chrono::NaiveDate)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    rd.flatten()
        .map(|f| f.path())
        .filter_map(|path| {
            let stem = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
            let day = chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()?;
            Some((path, day))
        })
        .collect()
}

/// The local day `e` happened on, whatever zone its host stamped it in.
fn local_day(e: &Event) -> Option<chrono::NaiveDate> {
    chrono::DateTime::parse_from_rfc3339(&e.ts)
        .ok()
        .map(|t| t.with_timezone(&chrono::Local).date_naive())
}

/// Every host's ledger events whose local day is in `from..=to`. A file is named by its writer's
/// local day, so a day either side is read too and each event is kept by its own stamp.
fn ledger_events(p: &Profile, from: chrono::NaiveDate, to: chrono::NaiveDate) -> Vec<Event> {
    ledger_lines_but(p, from, to, None)
        .into_iter()
        .map(|(_, e)| e)
        .collect()
}

/// The other hosts' ledger events whose local day is in `from..=to`: the agent rows another machine
/// added or filed, and the epic proposals it dropped, which this machine's chain event log never
/// holds (it is per machine). `notes log` and its `--trace` add them, so the intake record (Flow's
/// intake hours, Log's Intake) counts the fleet's rows as the cap does and a plan reads its
/// proposal's verdict anywhere; this host's own are in its log already. Another host's `capped`
/// refusals are not in the ledger, so they stay per machine.
///
/// Each comes with its ledger line, so the caller can drop one this record already holds: a
/// worker's ledger line is the same line the lease holder's `notes ingest import` copies into this
/// record word for word, and counting both would show the row twice.
pub(crate) fn ledger_elsewhere(
    p: &Profile,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Vec<(String, Event)> {
    // A host with no name writes no ledger, so every dir is another host's.
    let mine = ledger_dir(p);
    ledger_lines_but(p, from, to, mine.as_deref())
}

fn ledger_lines_but(
    p: &Profile,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
    skip: Option<&std::path::Path>,
) -> Vec<(String, Event)> {
    let Ok(hosts) = std::fs::read_dir(&p.intake_ledger) else {
        return vec![];
    };
    let one = chrono::Duration::days(1);
    let mut out = vec![];
    for host in hosts.flatten().filter(|h| Some(h.path().as_path()) != skip) {
        for (path, day) in ledger_files(&host.path()) {
            if day < from - one || day > to + one {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            out.extend(
                text.lines()
                    .filter_map(|l| Some((l, serde_json::from_str::<Event>(l).ok()?)))
                    .filter(|(_, e)| local_day(e).is_some_and(|d| d >= from && d <= to))
                    .map(|(l, e)| (l.to_string(), e)),
            );
        }
    }
    out
}

/// Why `project`'s board takes no more new rows today, or None when `taken` is under `cap`.
fn cap_why(project: &str, taken: usize, cap: usize) -> Option<String> {
    (taken >= cap).then(|| {
        format!(
            "{project} has taken its {cap} new agent rows for today ({taken} so far, the setting intake.daily_cap, QUEUE.md \"Admission\"): it takes only the person's own words (--want), a fault happening now (a #why/ at urgent) and work already on the board. A fault, security or broken-behaviour row is board work, which `notes improve` refuses (exit 3): it files now with a #why/ at urgent when it is happening now, else after the cap resets tomorrow (inbox-triage keeps its line and retries it). Keep only a nice-to-have with `notes improve {project} -- \"<text>\"`. Nothing was added"
        )
    })
}

/// What a paused board still takes, and where a refused row goes: a row the human asked
/// for in this session files with `--want human` (any human channel passes, `asked`); a fault,
/// security or broken-behaviour row is board work `notes improve` refuses, filed again once the board
/// reopens; only a session's own nice-to-have waits in its improve list.
fn still_takes(project: &str) -> String {
    format!(
        "takes only the person's own words, a fault happening now (a #why/ at urgent) and work already on the board (a `ptask split`, a plan phase): a row the human asked for in this session files with `--want human`; a fault, security or broken-behaviour row is board work, which `notes improve` refuses (exit 3), so file it again once the board reopens; keep only a nice-to-have of your own with `notes improve {project} -- \"<text>\"`. Nothing was added"
    )
}

/// Why a paused board (`#intake/paused`, `notes projects --intake`) takes no new agent row: the cap
/// at 0 for this one board, with the way back named.
fn paused_why(project: &str) -> String {
    format!(
        "{project} is paused for intake (#intake/paused on its project page; reopen it with `notes projects --intake {project} --set open` or on the Projects tab): it {}",
        still_takes(project)
    )
}

/// Why `row` may not be the next new agent row of `project`'s board today, or None when it may.
/// `pending` is the rows of the same write already counted, so a multi-row filing stops at the cap
/// too. A refusal is recorded as a [`CAPPED`] event, once a day for the same row.
pub(crate) fn cap_refusal(
    p: &Profile,
    project: &str,
    row: &str,
    want: Option<&str>,
    pending: usize,
) -> Result<Option<String>> {
    valve(p, project, row, want, pending, false)
}

/// [`cap_refusal`] for a row `ptask split` writes in place of a board row: work already on the
/// board, so it passes the valve while `notes-cap-split` is on, and the pass is on the record.
pub(crate) fn split_refusal(
    p: &Profile,
    project: &str,
    row: &str,
    pending: usize,
) -> Result<Option<String>> {
    let passes = admission::exempt(admission::CAP_SPLIT);
    valve(p, project, row, None, pending, passes)
}

/// The valve [`cap_refusal`] names: the pause and the cap. `passes` is a row the caller
/// knows passes it (a split); a row whose `#why/` is urgent passes too.
fn valve(
    p: &Profile,
    project: &str,
    row: &str,
    want: Option<&str>,
    pending: usize,
    passes: bool,
) -> Result<Option<String>> {
    if asked(admission::table(), admission::CAP_WANT, want) {
        return Ok(None);
    }
    let why = if crate::projects::intake_paused(p, project) {
        Some(paused_why(project))
    } else {
        let cap = crate::config::intake_daily_cap()? as usize;
        let today = chrono::Local::now().date_naive();
        let fleet = ledger_events(p, today, today);
        cap_why(project, admitted(&fleet, project) + pending, cap)
    };
    let Some(w) = why else { return Ok(None) };
    // A fault happening now is no new want: it passes the valve, and the pass is on the record.
    // An unreadable reason list passes nothing, so it tightens intake, never loosens it.
    let pass = passes
        || admission::exempt(admission::CAP_URGENT)
            && reasons::load().is_ok_and(|all| urgent_in(&all, row));
    let action = if pass { PASSED } else { CAPPED };
    note_once(p, action, project, row, &w);
    Ok((!pass).then_some(w))
}

/// The record's action for a row the pause or the cap would have refused and an admission row
/// passed (`notes-cap-urgent`, `notes-cap-split`): the count of passes is read from the record.
pub const PASSED: &str = "passed";

/// Whether `row`'s `#why/` is a reason at level urgent in `all`: a fault happening now (an outage,
/// a live exposure). The quick-fault a verify pass ranks a row with is no red or outage, and the
/// person's `requested` is theirs to give, so neither passes.
fn urgent_in(all: &[Reason], row: &str) -> bool {
    reasons::slug_of(row).is_some_and(|s| {
        s != ASKED && s != RANKED && all.iter().any(|r| r.slug == s && r.priority == "urgent")
    })
}

/// Record `action` ([`CAPPED`] or [`PASSED`]) for `row` on `project`'s agent board with the
/// valve's `why`, once a row a day: fleet-bench tries its red again every pass, and each try is no
/// new refusal or pass.
fn note_once(p: &Profile, action: &str, project: &str, row: &str, why: &str) {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let events = ingest::on_day(p, &today);
    let text = crate::md::task_text(row);
    let seen = |e: &Event| e.action == action && e.from == project && e.text == text;
    if events.iter().any(seen) {
        return;
    }
    let mut ev = Event::new(action, project, "", &text);
    ev.lane = "agent".into();
    ev.why = Some(why.split(" (").next().unwrap_or_default().to_string());
    ingest::record(p, &ev);
}

/// One local day of a board's intake: what the cap admitted, what it turned away, and the cap.
#[derive(serde::Serialize, Debug, PartialEq)]
pub struct DayCap {
    pub date: String,
    pub project: String,
    pub cap: u32,
    pub admitted: usize,
    pub refused: usize,
}

/// The projects `notes ingest cap` lists: every one named in `intake_gated` (it shows even on a
/// quiet day), and any other whose board took or was refused a row in `events`. The `"*"` entry
/// names no board, so under it a board shows once it took or was refused a row in the window.
fn capped_projects<'a>(events: impl IntoIterator<Item = &'a Event>) -> Vec<String> {
    let mut out = crate::config::intake_gated();
    out.retain(|g| g != crate::config::GATED_ALL);
    for e in events {
        let board = board_of(e);
        let capped = e.action == CAPPED && e.lane == "agent";
        if !board.is_empty() && (capped || counts_toward_cap(e, board)) {
            out.push(board.to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// `notes ingest cap`: the last `days` local days, oldest first and today last, of every project
/// with a board the cap touched: new agent rows the fleet admitted ([`counts_toward_cap`], from
/// every host's ledger, as the cap counts them) and rows the cap refused on this host ([`CAPPED`],
/// from its chain event log). A day an ungated board did neither has no line.
pub fn cap_days(p: &Profile, days: i64) -> Result<Vec<DayCap>> {
    let days = days.max(1);
    let refusals: Vec<Event> = ingest::recent(p, days)
        .into_iter()
        .filter(|e| e.action == CAPPED)
        .collect();
    let today = chrono::Local::now().date_naive();
    let fleet = ledger_events(p, today - chrono::Duration::days(days - 1), today);
    let projects = capped_projects(refusals.iter().chain(&fleet));
    let gated = crate::config::intake_gated();
    let cap = crate::config::intake_daily_cap()?;
    let mut out = Vec::new();
    for back in (0..days).rev() {
        let day = today - chrono::Duration::days(back);
        let date = day.format("%Y-%m-%d").to_string();
        for project in projects.iter().cloned() {
            let refused = refusals
                .iter()
                .filter(|e| e.ts.starts_with(&date) && e.from == project)
                .count();
            let on_day = fleet.iter().filter(|e| local_day(e) == Some(day));
            let admitted = admitted(on_day, &project);
            // A quiet day of an ungated board is no line; a gated one always is (agent-runtime's KPIs).
            if refused + admitted == 0 && !crate::config::gated_in(&gated, &project) {
                continue;
            }
            out.push(DayCap {
                refused,
                admitted,
                date: date.clone(),
                project,
                cap,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Reason> {
        reasons::parse(include_str!(
            "../../../../.config/inbox-triage/rules/priority-reasons.tsv"
        ))
        .unwrap()
    }

    #[test]
    fn every_refusal_carries_the_mark_the_shell_reads() {
        let t = Table::fixture();
        for row in [
            "- [ ] chore(ui): a nicer empty state #normal",
            "- [ ] feat(ui): a lobby filter #normal #why/feature",
        ] {
            let why = refusal_in(&t, &list(), "scratch", row, None).expect(row);
            assert!(why.contains(GATE_MARK), "{why}");
        }
    }

    #[test]
    fn source_of_truth_work_below_high_is_an_improvement() {
        let t = Table::fixture();
        let r = |row: &str| refusal_in(&t, &list(), "agent-runtime", row, None);
        // source-of-truth work below high is no critical work: an improvement (the human, 2026-12-08)
        for sot in [
            "- [ ] refactor(views): one reader for the budget, delete the copy #normal",
            "- [ ] refactor(views): one reader for the budget, delete the copy #normal #why/sot",
        ] {
            assert!(
                crate::improve::health_of(sot).is_none() && r(sot).is_some(),
                "{sot}"
            );
        }
    }

    #[test]
    fn an_evidenced_fault_a_requested_row_and_an_epic_pass_and_polish_is_refused() {
        let t = Table::fixture();
        let r = |row: &str| refusal_in(&t, &list(), "agent-runtime", row, None);
        for pass in [
            "- [ ] fix(dispatch): a reaped item restarts #high #why/runtime-fault",
            "- [ ] fix(ci): main is red #high #why/red-main",
            "- [ ] fix(views): the board is down #urgent #why/outage",
            "- [ ] epic(views): every tab reads hub-core",
            // health work by `notes improve --check`, whatever its reason
            "- [ ] test(probe): add a regression test for the probe #normal #why/upkeep",
            "- [ ] fix(ci): the shard takes 40s over budget on a flaky ci run #normal",
        ] {
            assert_eq!(r(pass), None, "{pass}");
        }
        assert_eq!(
            refusal_in(
                &t,
                &list(),
                "agent-runtime",
                "- [ ] feat(views): a chip #high",
                Some("human")
            ),
            None,
            "the person's want"
        );
        // NEGATIVE CONTROLS: a fault nobody is blocked by, polish, a feature, no reason at all, and
        // the person's ask claimed by a session's own tag or reason.
        for refused in [
            "- [ ] fix(dispatch): a log line says start twice #normal #why/fault",
            "- [ ] chore(views): tidy the chip colours #low #why/upkeep",
            "- [ ] feat(views): a sparkline on the KPI tab #normal #why/feature",
            "- [ ] feat(sessions): a new watch on idle panes #high",
            // a broken-behaviour word in a feature is no fault (ar-7912)
            "- [ ] feat(sessions): a watch for stuck panes #high",
            "- [ ] feat(views): a chip it tagged itself #high #requested",
            "- [ ] feat(views): a chip nobody asked for #high #why/requested",
            // a verify pass's rank for a row already on the board, never a new row's evidence
            "- [ ] fix(dispatch): a reaped item restarts #urgent #why/quick-fault",
        ] {
            let e = r(refused).unwrap_or_else(|| panic!("admitted: {refused}"));
            assert!(
                e.contains("evidenced fault")
                    && e.contains("runtime-fault")
                    && !e.contains("|sot")
                    && e.contains("notes improve agent-runtime"),
                "{e}"
            );
            assert!(
                !e.contains("|requested|") && !e.ends_with("|requested)"),
                "--want, not --why requested: {e}"
            );
        }
    }

    #[test]
    fn a_gap_a_verify_pass_files_under_its_epic_is_tied_to_that_epic_and_nothing_else_is() {
        let item = |action: &str, slug: &str, text: &str| {
            let mut e = Event::new(action, "agent-runtime", "", text);
            e.item = Some(slug.into());
            e
        };
        let events = [
            item(
                "item-added",
                "verify-ar-4819-2",
                "check(epics): verify ar-4819 Home's cards are the overview",
            ),
            item(
                "item-moved",
                "verify-ar-4819-2",
                "check(epics): verify ar-4819 Home's cards",
            ),
            item(
                "item-added",
                "ar-6520",
                "check(watch): chain-landed_unverified tripped",
            ),
            item(
                "item-added",
                "verify-ar-1-1",
                "fix(views): verify ar-1 is not a check(epics) row",
            ),
        ];
        assert_eq!(
            verified_epic(&events, "verify-ar-4819-2").as_deref(),
            Some("ar-4819")
        );
        assert_eq!(
            verified_epic(&events, "VERIFY-AR-4819-2").as_deref(),
            Some("ar-4819")
        );
        // NEGATIVE CONTROLS: an item that checks no epic, a verify-named slug whose row is not a
        // check(epics) row, and an item the record never held.
        for slug in ["ar-6520", "verify-ar-1-1", "verify-ar-9-9"] {
            assert_eq!(verified_epic(&events, slug), None, "{slug}");
        }
        // The row must sit under the epic the pass checked, not another one or none.
        let row = "- [ ] fix(views): see the CI card with data #size/s #of/ar-4819";
        assert!(under_epic(row, "ar-4819"));
        assert!(!under_epic(row, "ar-48"));
        assert!(!under_epic(
            "- [ ] fix(views): see the CI card #size/s #of/ar-1282",
            "ar-4819"
        ));
        assert!(!under_epic(
            "- [ ] fix(views): see the CI card #size/s",
            "ar-4819"
        ));
    }

    #[test]
    fn a_project_off_the_list_is_never_gated() {
        let row = "- [ ] chore(ui): tidy #low #why/upkeep";
        assert!(refusal_in(&Table::fixture(), &list(), "agent-runtime", row, None).is_some());
        // refusal reads the configured list; with no config it is the default, every board.
        assert!(refusal("unity-core-playground", row, None)
            .unwrap()
            .is_some());
        let named = ["agent-runtime".to_string()];
        assert!(!crate::config::gated_in(&named, "unity-core-playground"));
        assert!(crate::config::gated_in(
            &[crate::config::GATED_ALL.to_string()],
            "anything"
        ));
    }

    #[test]
    fn a_follow_up_from_a_plan_filed_row_is_a_plan_phase_and_one_from_any_other_is_not() {
        let added = |id: &str, origin: Option<&str>| {
            let mut e = Event::new("added", "agent-runtime", "", "feat(x): P3 focus passes");
            e.id = Some(id.into());
            e.origin = origin.map(str::to_string);
            e
        };
        let mut filed = added("ar-5610", Some("plan"));
        filed.action = "filed".into();
        let events = [
            added("ar-5604", Some("plan")),
            added("ar-5773", Some("agent-queue")),
            added("ar-9", None),
            filed,
        ];
        assert!(
            phase_of(&events, "ar-5604"),
            "the row a plan filed (ar-5824)"
        );
        assert!(phase_of(&events, "AR-5604"));
        assert!(
            phase_of(&events, "ar-5610"),
            "a phase that waited in the outbox as #origin/plan and triage filed"
        );
        // NEGATIVE CONTROLS: a row another writer filed, one with no origin, one not in the record.
        for id in ["ar-5773", "ar-9", "ar-1"] {
            assert!(!phase_of(&events, id), "{id}");
        }
        // The line's tie is its `#from/`; a line with none ties to no row.
        assert_eq!(
            crate::project_tasks::origin_item(
                "#agent #from/ar-5604 fix(rest): focus pass, views, skills and the rest #normal"
            )
            .as_deref(),
            Some("ar-5604")
        );
        assert_eq!(
            crate::project_tasks::origin_item("fix(rest): focus pass #normal"),
            None
        );
        // A pass of the phase is its fault or epic work; polish or a feature from it is not.
        assert!(split_reason(
            "fix(views): focus pass over the 43 views rows #normal #why/fault"
        ));
        assert!(split_reason(
            "feat(x): the next step #normal #why/epic-turn"
        ));
        for row in [
            "chore(ui): a nicer empty state #low #why/upkeep",
            "feat(ui): a new view #normal #why/feature",
            "fix(ui): no reason #normal",
        ] {
            assert!(!split_reason(row), "{row}");
        }
    }

    fn ev(action: &str, from: &str, to: &str, text: &str) -> Event {
        let mut e = Event::new(action, from, to, text);
        e.lane = "agent".into();
        e.by = "fleet-bench".into();
        e
    }

    #[test]
    fn the_cap_counts_a_new_agent_row_and_leaves_out_what_is_no_new_row() {
        let c = |e: &Event| counts_toward_cap(e, "agent-runtime");
        let row = "- [ ] fix(views): a chip is wrong #size/s";
        assert!(c(&ev("added", "agent-runtime", "", row)));
        assert!(c(&ev("filed", "", "agent-runtime", row)), "triage's filing");
        // NEGATIVE CONTROLS: another board, a join (dup), a refusal, the person's want and own add,
        // a story row, a plan's phase, an epic and a human-lane row are no new agent row of this board.
        assert!(!c(&ev("added", "other", "", row)));
        assert!(!c(&ev("filed", "", "other", row)));
        assert!(!c(&ev("dup", "agent-runtime", "", row)));
        assert!(!c(&ev(CAPPED, "agent-runtime", "", row)));
        let mut want = ev("added", "agent-runtime", "", row);
        want.want = Some("human".into());
        assert!(!c(&want));
        let mut own = ev("added", "agent-runtime", "", row);
        own.by = "human".into();
        assert!(!c(&own));
        let mut story = ev("added", "agent-runtime", "", row);
        story.origin = Some(ingest::ORIGIN_STORY.into());
        assert!(!c(&story));
        let mut phase = ev("added", "agent-runtime", "", row);
        phase.origin = Some(crate::project_tasks::ORIGIN_PLAN.into());
        assert!(!c(&phase), "a plan's phase is work already on the board");
        assert!(!c(&ev(
            "added",
            "agent-runtime",
            "",
            "- [ ] epic(views): every tab reads hub-core"
        )));
        let mut human_lane = ev("added", "agent-runtime", "", row);
        human_lane.lane = "human".into();
        assert!(!c(&human_lane));
        assert_eq!(
            admitted(
                &[ev("added", "agent-runtime", "", row), story],
                "agent-runtime"
            ),
            1
        );
    }

    #[test]
    fn the_cap_lists_every_board_that_took_or_was_refused_a_row_and_agent_runtime_always() {
        let row = "- [ ] fix(views): a chip is wrong #size/s";
        let mut story = ev("added", "story-only", "", row);
        story.origin = Some(ingest::ORIGIN_STORY.into());
        let events = [
            ev("added", "unity-core-playground", "", row),
            ev("filed", "", "demo", row),
            ev(CAPPED, "held-board", "", row),
            ev("dup", "dup-only", "", row),
            story,
        ];
        // with no config every board is gated ("*"), which names no board of its own
        assert_eq!(
            capped_projects(&events),
            ["demo", "held-board", "unity-core-playground"]
        );
        assert!(capped_projects(&[]).is_empty());
    }

    #[test]
    fn a_machine_want_is_gated_and_capped_and_a_human_channel_passes() {
        let t = Table::fixture();
        let polish = "- [ ] chore(views): tidy the chip colours #low #why/upkeep";
        let r = |want: Option<&str>| refusal_in(&t, &list(), "agent-runtime", polish, want);
        assert!(r(None).is_some());
        for machine in ["ask", "outbox"] {
            assert!(
                r(Some(machine)).is_some(),
                "--want {machine} is no ask of the person"
            );
            assert!(!asked(&t, admission::CAP_WANT, Some(machine)));
        }
        for human in ["human", "phone"] {
            assert_eq!(r(Some(human)), None, "--want {human}");
            assert!(asked(&t, admission::CAP_WANT, Some(human)));
        }
        // the record: a machine want is a new row the cap counts, a human one is not
        let row = "- [ ] fix(views): a chip is wrong #size/s";
        for (want, counts) in [("ask", true), ("outbox", true), ("human", false)] {
            let mut e = ev("added", "agent-runtime", "", row);
            e.want = Some(want.into());
            assert_eq!(counts_in(&t, &e, "agent-runtime"), counts, "{want}");
        }
    }

    #[test]
    fn a_row_that_is_off_removes_its_skip_and_the_rest_stay() {
        let on = Table::fixture();
        let row = "- [ ] fix(views): a chip is wrong #size/s";
        let epic = "- [ ] epic(views): every tab reads hub-core";
        let health = "- [ ] test(probe): add a regression test for the probe #normal #why/upkeep";
        let sot =
            "- [ ] refactor(views): one reader for the budget, delete the copy #normal #why/sot";
        let all = list();
        let off = |id: &str| {
            let mut rows = vec![
                admission::GATE_WANT,
                admission::GATE_EPIC,
                admission::GATE_HEALTH,
                admission::GATE_WHY,
                admission::CAP_WANT,
                admission::CAP_PERSON,
                admission::CAP_STORY,
                admission::CAP_EPIC,
                admission::CAP_DUP,
            ];
            rows.retain(|r| *r != id);
            Table::of(&rows)
        };
        let g = |t: &Table, row: &str, want| refusal_in(t, &all, "agent-runtime", row, want);
        assert_eq!(g(&on, epic, None), None);
        assert!(g(&off(admission::GATE_EPIC), epic, None).is_some());
        assert_eq!(g(&on, health, None), None);
        assert!(g(&off(admission::GATE_HEALTH), health, None).is_some());
        assert!(g(&on, sot, None).is_some());
        let red = "- [ ] fix(ci): main is red #high #why/red-main";
        assert_eq!(g(&on, red, None), None);
        assert!(g(&off(admission::GATE_WHY), red, None).is_some());
        assert_eq!(g(&on, row, Some("human")), None);
        assert!(g(&off(admission::GATE_WANT), row, Some("human")).is_some());
        // an empty table (an unreadable file) exempts nothing
        assert!(g(&Table::default(), epic, Some("human")).is_some());
        // the cap's count follows its rows the same way
        let count = |t: &Table, e: &Event| counts_in(t, e, "agent-runtime");
        let mut story = ev("added", "agent-runtime", "", row);
        story.origin = Some(ingest::ORIGIN_STORY.into());
        assert!(!count(&on, &story) && count(&off(admission::CAP_STORY), &story));
        let mut phase = ev("added", "agent-runtime", "", row);
        phase.origin = Some(crate::project_tasks::ORIGIN_PLAN.into());
        assert!(!count(&on, &phase) && count(&off(admission::CAP_PLAN), &phase));
        let mut own = ev("added", "agent-runtime", "", row);
        own.by = "human".into();
        assert!(!count(&on, &own) && count(&off(admission::CAP_PERSON), &own));
        let ep = ev("added", "agent-runtime", "", epic);
        assert!(!count(&on, &ep) && count(&off(admission::CAP_EPIC), &ep));
        let mut want = ev("added", "agent-runtime", "", row);
        want.want = Some("human".into());
        assert!(!count(&on, &want) && count(&off(admission::CAP_WANT), &want));
        let dup = ev("dup", "triage", "agent-runtime", row);
        assert!(!count(&on, &dup) && count(&off(admission::CAP_DUP), &dup));
    }

    #[test]
    fn the_cap_holds_the_row_at_the_cap_and_not_before_and_names_it() {
        assert_eq!(cap_why("agent-runtime", 9, 10), None);
        let w = cap_why("agent-runtime", 10, 10).expect("row 11 is held");
        assert!(
            w.contains("10 new agent rows") && w.contains("intake.daily_cap"),
            "{w}"
        );
        assert!(w.contains("notes improve agent-runtime"), "{w}");
        assert!(w.contains("broken-behaviour row is board work"), "{w}");
        assert!(still_takes("agent-runtime").contains("broken-behaviour row is board work"));
        // A cap of 0 takes no row at all; it no longer means no cap.
        assert!(cap_why("agent-runtime", 0, 0).is_some());
    }

    /// An `added` agent row on `board`, stamped `ts`, as a session's `notes ptask --agent add` records it.
    fn added(board: &str, text: &str, ts: &str) -> Event {
        let mut e = Event::new("added", board, "", text);
        e.lane = "agent".into();
        e.origin = Some("project-stage-check".into());
        e.ts = ts.into();
        e
    }

    /// `events` as ledger JSONL.
    fn ledger_lines(events: &[Event]) -> String {
        events
            .iter()
            .map(|e| serde_json::to_string(e).unwrap() + "\n")
            .collect()
    }

    #[test]
    fn a_board_counts_the_new_rows_every_host_admitted_not_only_this_machines() {
        let dir = std::env::temp_dir().join(format!("gate-ledger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let now = chrono::Local::now();
        let cap = crate::config::intake_daily_cap().unwrap() as usize;
        // This host files one counted gungan row, a plan phase and a person's row.
        ingest::record(&p, &added("gungan", "chore(ci): one", &now.to_rfc3339()));
        let mut phase = added("gungan", "feat(x): a phase", &now.to_rfc3339());
        phase.origin = Some(crate::project_tasks::ORIGIN_PLAN.into());
        ingest::record(&p, &phase);
        let mut human = added("gungan", "fix(x): a person's row", &now.to_rfc3339());
        human.lane = "human".into();
        ingest::record(&p, &human);
        let today = now.date_naive();
        assert_eq!(admitted(&ledger_events(&p, today, today), "gungan"), 1);
        // Another host (razer-laptop on 11-30, ar-7571) filed the rest of the cap, stamped in UTC
        // in a file named by its UTC day, plus one row yesterday and one on another board.
        let utc = now.with_timezone(&chrono::Utc);
        let mut rows: Vec<Event> = (1..cap)
            .map(|i| added("gungan", &format!("chore(ci): {i}"), &utc.to_rfc3339()))
            .collect();
        rows.push(added("other", "x", &utc.to_rfc3339()));
        let other = p.intake_ledger.join("ar7571-other-host");
        std::fs::create_dir_all(&other).unwrap();
        let named = other.join(format!("{}.jsonl", utc.date_naive()));
        std::fs::write(named, ledger_lines(&rows)).unwrap();
        let yesterday = now - chrono::Duration::days(1);
        let old = [added("gungan", "old", &yesterday.to_rfc3339())];
        let named = other.join(format!("{}.jsonl", yesterday.date_naive()));
        std::fs::write(named, ledger_lines(&old)).unwrap();
        // NEGATIVE CONTROL: this machine's record alone holds one row, under the cap (the bug).
        let local = ingest::on_day(&p, &now.format("%Y-%m-%d").to_string());
        assert_eq!(admitted(&local, "gungan"), 1);
        assert_eq!(admitted(&ledger_events(&p, today, today), "gungan"), cap);
        let why = cap_refusal(&p, "gungan", "- [ ] chore(ci): one more", None, 0).unwrap();
        assert!(why.is_some_and(|w| w.contains("has taken its")));
        assert_eq!(
            cap_refusal(&p, "other", "- [ ] chore(ci): x", None, 0).unwrap(),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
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
        // Another host (razer-laptop runs inbox-triage, 2026-12-07) admitted one more.
        let other = p.intake_ledger.join("log-other-host");
        std::fs::create_dir_all(&other).unwrap();
        let theirs = [added("gungan", "chore(ci): theirs", &now.to_rfc3339())];
        std::fs::write(other.join(format!("{today}.jsonl")), ledger_lines(&theirs)).unwrap();
        let elsewhere = ledger_elsewhere(&p, today, today);
        assert_eq!(
            elsewhere.len(),
            1,
            "only the other host's row: {elsewhere:?}"
        );
        assert!(elsewhere[0].1.text.contains("theirs"));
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
        // `--days 0` still reads nothing, theirs included; the daily note reads the same day.
        assert!(ingest::log_events(&p, None, Some(0)).0.is_empty());
        let day = ingest::fleet_day(&p, &today.to_string());
        assert!(day.iter().any(|e| e.text.contains("theirs")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_epic_proposal_dropped_on_one_host_reads_dropped_on_another_not_pending() {
        // ar-8474: a plan approved here proposed its epic (the outbox line, in this record); the
        // triage host dropped it, and only its own record held the drop, so here it read pending.
        let base = std::env::temp_dir().join(format!("gate-ledger-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let here = crate::config::test_profile(base.join("here").to_str().unwrap());
        let triager = crate::config::test_profile(base.join("triager").to_str().unwrap());
        let tag = "#plan/my-plan";
        let proposal = format!("#from/ab12 epic(ui): a lobby {tag}");
        ingest::record(&here, &Event::new("added", "outbox", "", &proposal));
        let mut dropped = Event::new("dropped", "outbox", "", &proposal);
        dropped.why = Some("not one outcome".into());
        ingest::record(&triager, &dropped);
        // A dropped line that is no epic, and an epic row dropped from a board (a backlog event
        // with its id), stay in the triager's record alone.
        ingest::record(
            &triager,
            &Event::new("dropped", "outbox", "", "fix(x): y #plan/my-plan"),
        );
        ingest::record(
            &triager,
            &Event::row(
                "dropped",
                "ui",
                "",
                "agent",
                &format!("- [ ] {proposal} <!-- id:ui-9 -->"),
            ),
        );
        // This host's own dropped epic is in its record and its own ledger: read once, not twice.
        let mine = "#from/cd34 epic(ui): a shop #plan/mine";
        ingest::record(&here, &Event::new("dropped", "outbox", "", mine));
        assert_eq!(ingest::trace_events(&here, "#plan/mine").len(), 1);
        // The agent store's sync: the triager's ledger dir lands beside this host's.
        let theirs = ledger_dir(&triager).unwrap();
        std::fs::create_dir_all(&here.intake_ledger).unwrap();
        std::fs::rename(&theirs, here.intake_ledger.join("triage-host")).unwrap();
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
        // The cap never counts a drop.
        let today = chrono::Local::now().date_naive();
        assert_eq!(admitted(&ledger_events(&here, today, today), "outbox"), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_new_ledger_day_deletes_only_this_hosts_files_past_the_days_kept() {
        let dir = std::env::temp_dir().join(format!("gate-ledger-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let mine = ledger_dir(&p).unwrap();
        std::fs::create_dir_all(&mine).unwrap();
        let today = chrono::Local::now().date_naive();
        let day = |back: i64| format!("{}.jsonl", today - chrono::Duration::days(back));
        for name in [
            day(LEDGER_KEEP_DAYS),
            day(LEDGER_KEEP_DAYS + 1),
            "notes.txt".into(),
        ] {
            std::fs::write(mine.join(name), "").unwrap();
        }
        ledger_note(
            &p,
            &added(
                "gungan",
                "chore(ci): one",
                &chrono::Local::now().to_rfc3339(),
            ),
        );
        assert!(mine.join(day(0)).exists());
        assert!(mine.join(day(LEDGER_KEEP_DAYS)).exists());
        assert!(!mine.join(day(LEDGER_KEEP_DAYS + 1)).exists());
        assert!(mine.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_fault_happening_now_passes_the_valve_and_a_high_reason_still_waits() {
        let all = list();
        for pass in [
            "- [ ] fix(views): the board is down #urgent #why/outage",
            "- [ ] fix(hub): a token is served in the page #urgent #why/live-exposure",
            // the level is the reason's, not the row's tag
            "- [ ] fix(views): the board is down #normal #why/outage",
        ] {
            assert!(urgent_in(&all, pass), "{pass}");
        }
        // NEGATIVE CONTROLS: high still waits, a verify pass's rank and the person's reason are
        // no session's to give, and no reason at all is no fault.
        for held in [
            "- [ ] fix(dispatch): a reaped item restarts #urgent #why/runtime-fault",
            "- [ ] fix(ci): main is red #high #why/red-main",
            "- [ ] fix(dispatch): a reaped item restarts #urgent #why/quick-fault",
            "- [ ] feat(views): a chip #urgent #why/requested",
            "- [ ] fix(views): the board is down #urgent",
        ] {
            assert!(!urgent_in(&all, held), "{held}");
        }
    }
}
