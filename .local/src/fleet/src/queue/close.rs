//! The close side of `move` and `drop` (src/queue/moveverbs.rs, src/queue/cancelverbs.rs): the checks a close ok
//! passes and what a close writes past the move. The verb keeps the flow (the lock, the forge read of a
//! landed_by_other --why, the watch and red checks, the move itself) and calls these:
//!
//! - `close-check <file> --end E --why W --glue <entry> --kinds .. --unrated ..`: whether done ok may
//!   close the item, read from the queue with no gh call. Refused: a `pr:` with no `merged:` (an ok close
//!   strands the open PR: nothing reads the item again and its after: items start on work that never
//!   landed, #1145, #1146); an `open_pr:` waiting on its validate item's verdict, which lands it (closed
//!   ok first it is stamped no-pr and the verdict has no item to land, #5194 sat 18 h, ar-8576), exit 7;
//!   a phase item whose phase is still open in its plan, exit 9 ([`open_phase`]); a `check(epics)` verify
//!   item whose epic is still open with no gap row of it filed ([`verify_open`]); a landed_by_other close
//!   with no `pr:` and no --why naming the PR; and a close by a session or script (setverbs.rs who) that would
//!   stamp no-pr with no --why (ar-9097: the reason sat in a body, a plan or a transcript).
//! - `close-stamp <file> --status S [--why W] [--as A] [--end E] [--glue <entry>] --held`: status:,
//!   finished: and what the close records past them, in one write, the caller holding the lock: a
//!   cancel's cancelled_by:, cancel_why: and cancel_as:; a failed close's reason in note: ([`fail_note`])
//!   and its end_reason: (`failed` when none says how the run ended, ar-8501, ar-9764: the closer ended it
//!   itself; `stopped` is reap's, a run that ended without closing, ar-11268); for a close ok
//!   its kind ([`phase_is_check`]) and its --why, a landed_by_other one on its note ahead of any it had,
//!   any other as close_why:. A landed or cancelled close drops end_reason: (landed_by_other keeps it),
//!   and every close drops a close_why: from an earlier one.
//! - In process, for drop and return (cancelverbs.rs, returnverbs.rs): a cancel's --why is one line, a
//!   drop --as has a --why to drop the row with, and a session or script drops with a reason
//!   ([`cancel_refusal`]); the reason a cancel records, with the ask or the human's words that settled it
//!   ([`cancel_why`]); and a session's plain drop of an item that works a board row is refused: reap reads
//!   it as a failed run and the next fill starts the row again while the work is moot or owned elsewhere
//!   (ar-8161, [`row_refusal`]).
//!
//! Exit: 0 done; 1 a refusal (its words on stderr); 7 an open PR waiting on its validate item; 9 a phase
//! still open; 64 a bad call; 74 a write that failed.

use super::cli::{EX_IOERR, EX_NO};
use super::items::header_last;
use super::outcome::{outcome, Rule};
use super::plan::{self, Phase};
use super::{board, gate, hold, setverbs, store};
use crate::store::set::write_header;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::ere::Ere;
use std::path::Path;

pub(crate) const OPS: [(&str, &[&str]); 2] = [
    (
        "close-check",
        &["--end", "--why", "--glue", "--kinds", "--unrated"],
    ),
    (
        "close-stamp",
        &[
            "--status",
            "--why",
            "--as",
            "--end",
            "--proves-run",
            "--glue",
            "--held",
        ],
    ),
];

const EX_VALIDATE_OPEN: i32 = 7; // mechanism: the exit a move's caller reads (moveverbs.rs, fleet-dispatch settle.sh)
const EX_PHASE_OPEN: i32 = 9; // mechanism: the exit a move's caller reads (moveverbs.rs)
/// The note a failed close with no reason gets; lane_note leaves it out.
const NO_REASON: &str = "closed failed with no reason given";
/// A plan line that declares its phase needed no PR: "(no PR: ...)", ", no PR", "no PR:" or "board
/// only" (the phase brief, plan_item_rows), so a phase whose prose only mentions "no PR" ("items with no
/// PR open") is not one.
const NO_PR: &str = r"\(no PR\b|[-,;] no PR\b|\bno PR[:)]|\bboard only\b";
/// The title a verify item and its story row lead with (fleet-dispatch epics.sh reconcile_epics).
const VERIFY_TITLE: &str = "check(epics): verify ";

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    op(c, &setverbs::who())
}

/// The op, `who` the session or item a close is attributed to (empty for a terminal).
fn op(c: &Call, who: &str) -> Result<i32, String> {
    match c.op.as_str() {
        "close-check" => close_check(c, who),
        "close-stamp" => close_stamp(c, who),
        _ => unreachable!("OPS lists only the ops above"),
    }
}

/// The note model-lane files with a run's outcome: the item's, but not the placeholder a failed close with
/// no reason gets, which says nothing about the run.
pub(super) fn lane_note(f: &Path) -> String {
    let n = store::field(f, "note");
    if n.starts_with(NO_REASON) {
        String::new()
    } else {
        n
    }
}

fn refuse(msg: &str, rc: i32) -> i32 {
    eprintln!("agent-queue: {msg}");
    rc
}

/// The plan's checklist as plan_phase_list reads it (`<glue> glue plan-phases <plan>`); none when it
/// cannot be read.
fn plan_list(glue: &str, plan: &str) -> Option<Vec<Phase>> {
    let (rc, out) = hold::run(glue, &["glue", "plan-phases", plan], &[]);
    if rc != 0 {
        return None;
    }
    plan::phases(&out).ok()
}

/// Whether an untyped plan item closed ok with no PR takes kind check: its plan ticks every phase it ran
/// as needing none ([`NO_PR`]). A phase is typed only by the `type(area):` its line leads with, so a
/// human's board or data phase read as kind pr and its clean close as a no-pr miss: 50 of 202 no-pr
/// closes in the 7 days to 2026-12-11 (ar-8838). A typed item keeps its kind, so a declared fix closed
/// with no PR still counts.
fn phase_is_check(f: &Path, glue: &str) -> bool {
    let get = |k: &str| store::field(f, k);
    if !get("type").is_empty() || !get("pr").is_empty() {
        return false;
    }
    let (plan, phases) = (get("plan"), get("phases"));
    if plan.is_empty() || phases.is_empty() {
        return false;
    }
    let Some(list) = plan_list(glue, &plan) else {
        return false;
    };
    let no_pr = Ere::icase(NO_PR);
    let ws: Vec<&str> = phases.split(' ').filter(|w| !w.is_empty()).collect();
    !ws.is_empty()
        && ws.iter().all(|w| {
            let m: Vec<&Phase> = list.iter().filter(|p| plan::n_text(&p.n) == *w).collect();
            m.len() == 1 && m[0].state == "done" && no_pr.is_match(&m[0].name)
        })
}

/// The refusal of an `open_pr:` that waits on its validate item's verdict, none when the item has a
/// `pr:`, no open PR or no validate item, or that item reviews another PR (a split item's other repo, an
/// older PR). A validate item that cannot be read is no refusal.
fn validate_open(dir: &Path, f: &Path, slug: &str) -> Option<String> {
    let get = |k: &str| store::field(f, k);
    let (op, vi) = (get("open_pr"), get("validate"));
    if !get("pr").is_empty() || op.is_empty() || vi.is_empty() {
        return None;
    }
    let vf = gate::find_item(dir, &vi).ok().flatten()?;
    let rp = store::field(&vf, "review_pr").to_lowercase();
    let ops = format!(" {} ", op.to_lowercase());
    if !rp.is_empty() && !ops.contains(&format!(" {rp} ")) && !ops.contains(&format!("#{rp} ")) {
        return None;
    }
    let state = store::state_of(dir, &vf.to_string_lossy());
    Some(format!(
        "{slug} has open_pr:{op} waiting on its validate item {vi} ({state}): done ok would stamp it no-pr and strand the PR. It lands through {vi}'s verdict (agent-land records the merge and closes {slug}), so move it to review meanwhile (agent-queue move {slug} review)"
    ))
}

/// The open phases of a phase item closed ok with no `pr:` and no `report:`, as "N M" and its plan; none
/// when it is done there. A phase item has plan: and phases:, else carries add_plan's brief, "Phase N of the
/// plan <path>:"; one that works a board row is judged by the lines that carry the row's id, so a line moved
/// or reworded is still its own. Closed with its box open, the phase has no item left to run it (ar-8827,
/// ar-9064); a legit no-PR phase ticks it "(no PR: <why>)" first. A row no line carries, or a plan that is
/// gone, is not judged.
fn open_phase(f: &Path, glue: &str) -> Option<(String, String)> {
    let get = |k: &str| store::field(f, k);
    if !get("pr").is_empty() || !get("report").is_empty() {
        return None;
    }
    let mut plan = get("plan");
    let mut ph = String::new();
    if !plan.is_empty() {
        ph = get("phases");
    }
    if ph.is_empty() {
        let body = hold::body(f);
        if let Some((path, ns)) = hold::phase_brief_numbers(&body) {
            plan = path.to_string();
            ph = ns.join(" ");
        }
    }
    if plan.is_empty() || ph.is_empty() || !Path::new(&plan).is_file() {
        return None;
    }
    let list = plan_list(glue, &plan)?;
    let row = hold::item_row(&f.to_string_lossy());
    let open = plan::open_of(&list, &ph.replace(',', " "), &row)?;
    (!open.is_empty()).then_some((open, plan))
}

/// The rows `notes ptask split` cut a row into: its marker reads `dropped: split -> <id>, <id>`.
fn split_ids(parent: &board::Board) -> Vec<String> {
    parent
        .rows
        .iter()
        .filter_map(|r| r.marker.split_once("dropped: split -> "))
        .flat_map(|(_, t)| {
            // the ids are the leading comma-separated tokens; the first word that is no id ends them
            let mut ids = Vec::new();
            for w in t.split_whitespace() {
                let id = w.trim_end_matches(',');
                if id.is_empty() || id.starts_with('<') || id.contains(':') {
                    break;
                }
                ids.push(id.to_string());
                if !w.ends_with(',') {
                    break;
                }
            }
            ids
        })
        .collect()
}

/// Whether one of `kids` is still open or started with `#from/<slug>`.
fn kid_open(kids: &board::Board, slug: &str) -> bool {
    let want = format!("from/{}", slug.to_lowercase());
    kids.rows
        .iter()
        .any(|r| r.open() && r.tags.iter().any(|t| t.to_lowercase() == want))
}

/// Whether the item's own board row was split (`notes ptask split` stamps it `dropped: split -> <ids>`)
/// and one of those rows is still open or started with `#from/<slug>`: the phase's work lives there, so
/// done ok is the right close (ar-10561: ucp-4706 was split as briefed, was refused, and closed cancelled
/// as a duplicate, which reads as dropped work). The stamp is what tells a split from an outbox follow-up,
/// which carries `#from/<slug>` too and must not excuse an open phase. An unreadable board is no
/// children: the refusal stands.
fn split_children_open(f: &Path, slug: &str) -> bool {
    // `notes ptask split` stamps and tags by the row's id, which the item's slug need not be.
    let row = hold::item_row(&f.to_string_lossy());
    let id = row
        .rsplit(':')
        .next()
        .filter(|k| !k.is_empty())
        .unwrap_or(slug);
    let Some(parent) = board::read(board::NOTES, "", &[id.to_string()]) else {
        return false;
    };
    let ids = split_ids(&parent);
    !ids.is_empty() && board::read(board::NOTES, "", &ids).is_some_and(|kids| kid_open(&kids, id))
}

/// The epic a verify item checks: the id its title names, `check(epics): verify <id> ...` (fleet-dispatch
/// reconcile_epics); none for any other item.
fn verify_epic(f: &Path) -> Option<String> {
    let t = store::field(f, "title");
    let id = t.strip_prefix(VERIFY_TITLE)?.split_whitespace().next()?;
    Some(id.to_lowercase())
}

/// Whether `s` carries `#of/<epic>` (`of/<epic>` for a row's tag) as a whole tag: `of/gm-5` is neither
/// `of/gm-50` nor `of/gm-5_b`, and `prof/gm-5` is none; a tab, bracket or sentence mark around it is no part of it.
fn names_epic(s: &str, epic: &str) -> bool {
    let (s, want) = (s.to_lowercase(), format!("of/{epic}"));
    let id_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/');
    s.match_indices(&want).any(|(i, _)| {
        let tail = s[i + want.len()..].chars().next();
        !s[..i].chars().next_back().is_some_and(id_char) && !tail.is_some_and(id_char)
    })
}

/// Whether the feed (`notes board --json --waiting`) carries a gap of `epic`: an open or waiting row
/// tagged `#of/<epic>` that is no verify of it, or such a line in the outbox or an Inbox, where the
/// brief's `notes ptask --owner agent add` puts a gap row until inbox-triage files it.
fn epic_gap_filed(feed: &board::Board, epic: &str) -> bool {
    let row = |r: &board::Row| {
        r.open() && !r.title.starts_with(VERIFY_TITLE) && r.tags.iter().any(|t| names_epic(t, epic))
    };
    feed.rows.iter().chain(&feed.waiting).any(row)
        || feed
            .inbox
            .iter()
            .any(|l| !l.contains(VERIFY_TITLE) && names_epic(l, epic))
}

/// The refusal of a verify item closed ok while its epic is still open and no gap row of it was filed: the
/// run closes the epic on its proof or files a row per gap, else no landing queues the epic's next verify
/// and it sits in landed_unverified (20 verify items closed ok in 3 days while it stayed at 8, ar-11555).
/// A board that cannot be read, or an epic it does not find, is no refusal. `notes` is the board's
/// reader ([`board::NOTES`]).
fn verify_open(notes: &str, f: &Path, slug: &str) -> Option<String> {
    let epic = verify_epic(f)?;
    let st = board::read(notes, "", std::slice::from_ref(&epic))?;
    if !st.rows.iter().any(|r| {
        r.open()
            && r.id
                .as_deref()
                .is_some_and(|i| i.eq_ignore_ascii_case(&epic))
    }) {
        return None;
    }
    let feed = board::read_live(notes, "")?;
    (!epic_gap_filed(&feed, &epic)).then(|| format!(
        "{slug} verifies epic {epic}, which is still open, and no open row, outbox or Inbox line carries #of/{epic}, so done ok would leave the epic landed and unverified with nothing to check it again. Close the epic on its proof (notes ptask <project> done {epic} --proof \"<evidence>\"), or file one gap row per gap (notes ptask <project> --owner agent add --detail \"goal: ...\" --detail \"check: ...\" -- \"fix(<area>): <gap> #of/{epic}\"), then close; when only the human can judge it, agent-ask post --task {slug} holds the item on their answer"
    ))
}

fn close_check(c: &Call, who: &str) -> Result<i32, String> {
    let f = Path::new(c.word(0, "an item file")?);
    let dir = Path::new(c.need("--dir")?);
    let glue = c.need("--glue")?;
    let (end, why) = (c.flag("--end").unwrap_or(""), c.flag("--why").unwrap_or(""));
    let get = |k: &str| store::field(f, k);
    let slug = get("slug");
    let pr = get("pr");
    if !pr.is_empty() && get("merged").is_empty() {
        return Ok(refuse(&format!(
            "{slug} has pr:{pr} and no merged:, so done ok would close it with the PR open: land it with agent-land <N>, which records the merge, or move it to review until the PR merges (fleet-dispatch reap closes it then)"
        ), EX_NO));
    }
    if let Some(m) = validate_open(dir, f, &slug) {
        return Ok(refuse(&m, EX_VALIDATE_OPEN));
    }
    if let Some((open, plan)) = open_phase(f, glue).filter(|_| !split_children_open(f, &slug)) {
        return Ok(refuse(&format!(
            "{slug} is phase {open} of {plan}, still \"- [ ]\" there, and has no pr:, so done ok would close it with nothing left to run that phase. A phase split into rows (notes ptask split <its row>) closes ok while one of them is open. A stopped phase is held: agent-ask post --task {slug}, which reap holds the item on once its session is gone, or an after: hold on the item that unblocks it (one-shot references/landing.md \"Blocked on another queue item\"). A phase that needed no change ticks its box \"(no PR: <why>)\" first; work no longer wanted closes done --status cancelled --why \"<why>\""
        ), EX_PHASE_OPEN));
    }
    if let Some(m) = verify_open(board::NOTES, f, &slug) {
        return Ok(refuse(&m, EX_NO));
    }
    let lbo = end == "landed_by_other";
    // A landed_by_other close has its proof: pr: (settle_landed records the phases' PR first) or a --why
    // the bash read as merged at the forge.
    if lbo && pr.is_empty() && why.is_empty() {
        return Ok(refuse(&format!(
            "{slug} closes as landed_by_other with no pr:, so --why names the merged PR that landed it: --why \"landed by <owner>/<repo>#N\""
        ), EX_NO));
    }
    // The close's why: only a session or script owes one, and an item close-stamp types check never
    // reads no-pr.
    if !why.is_empty() || who.is_empty() || phase_is_check(f, glue) {
        return Ok(0);
    }
    let rule = Rule::of(c)?;
    let Some(mut h) = header_last(&f.to_string_lossy()) else {
        return Ok(0);
    };
    h.insert("status".into(), "ok".into());
    h.insert(
        "end_reason".into(),
        if lbo { end.into() } else { String::new() },
    );
    if outcome(&h, &rule) != Some("no-pr") {
        return Ok(0);
    }
    Ok(refuse(&format!(
        "{slug} is a {} item with no pr:, so done ok stamps it no-pr: say why it opened no PR, one line: agent-queue move {slug} done --status ok --why \"<what made a PR unneeded, and what proves it>\"; a PR's work closes through agent-land <N>",
        get("type")
    ), EX_NO))
}

/// The note a failed close records (note_add's field, which agent-queue show prints): --why when the
/// caller has one, else none when an --end, an end_reason: or a note set before the close already says
/// why, else that the close gave none and who closed it, so no failed item ends with no reason
/// (ar-9031: 29 of 30 sampled failed items had none). A note a --why replaces stays after `; was: `.
fn fail_note(f: &Path, end: &str, why: &str, who: &str) -> Option<String> {
    let old = store::field(f, "note");
    let note = if !why.is_empty() {
        why.to_string()
    } else if !end.is_empty()
        || !kept_note(&old).is_empty()
        || !store::field(f, "end_reason").is_empty()
    {
        return None;
    } else if who.is_empty() {
        NO_REASON.to_string()
    } else {
        format!("{NO_REASON} ({who})")
    };
    Some(note_over(&note, &old))
}

/// What a new note keeps of the item's old one: the oldest `was:`, so an item noted again and again
/// grows no chain.
fn kept_note(old: &str) -> &str {
    old.split_once("; was: ").map_or(old, |(_, w)| w)
}

/// `note` with what the session itself wrote there kept after `; was: `.
pub(crate) fn note_over(note: &str, old: &str) -> String {
    match kept_note(old) {
        "" => note.to_string(),
        was => format!("{note}; was: {was}"),
    }
}

/// The header keys a close sets past status and finished, and the keys it drops.
type Stamp = (Vec<(String, String)>, Vec<&'static str>);

/// The (key, value) pairs of a header write, an empty value skipped.
fn pairs(kv: &[(&str, &str)]) -> Vec<(String, String)> {
    kv.iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect()
}

/// A cancelled close: who cancelled it, why and as what, its end_reason dropped.
fn stamp_cancelled(why: &str, as_: &str, who: &str) -> Stamp {
    let set = pairs(&[
        ("cancelled_by", who),
        ("cancel_why", why),
        ("cancel_as", as_),
    ]);
    (set, vec!["close_why", "end_reason"])
}

/// A failed close: its note (fail_note) and how its run ended. Every failed close says how its run
/// ended, but a canary's failure is its oracle's verdict. One that names no end was closed by its own
/// session, job or script, so it records `failed`, its reason in the note; `stopped` is reap's alone, a run
/// that ended without closing its item (ar-11268).
fn stamp_failed(f: &Path, end: &str, why: &str, who: &str) -> Stamp {
    let note = fail_note(f, end, why, who).unwrap_or_default();
    let unsaid = end.is_empty()
        && store::field(f, "end_reason").is_empty()
        && store::field(f, "from") != "canary";
    let end = if unsaid { "failed" } else { end };
    (
        pairs(&[("note", &note), ("end_reason", end)]),
        vec!["close_why"],
    )
}

/// An ok close: type check for a check phase. A landed_by_other close keeps its why as the note (an
/// older note after `; was: `) and its end_reason; any other keeps its why as close_why and drops
/// end_reason.
fn stamp_ok(f: &Path, end: &str, why: &str, check: bool) -> Stamp {
    let ty = if check { "check" } else { "" };
    if end != "landed_by_other" {
        let drop = if why.is_empty() {
            vec!["close_why", "end_reason"]
        } else {
            vec!["end_reason"]
        };
        return (pairs(&[("type", ty), ("close_why", why)]), drop);
    }
    let old = store::field(f, "note");
    let note = match (why.is_empty(), old.is_empty()) {
        (true, _) => String::new(),
        (false, true) => why.to_string(),
        (false, false) => format!("{why}; was: {old}"),
    };
    let set = pairs(&[("type", ty), ("note", &note), ("end_reason", end)]);
    (set, vec!["close_why"])
}

/// A close ok's times when its red is a CronJob's alert, `run` that job's next run (redclose.rs cron_run; empty for
/// none): proves_run: takes it, and so does proves_at: unless its fixer set a later one. triage holds the cause to proves_at:,
/// with a proves_run: beside it for up to TRIAGE_PROVES_DAYS, else for a day (bench/causes.rs holds_until). A proves_at: that
/// repeats proves_run: is an earlier close's stamp, not a fixer's, so it is taken afresh (ar-10954). A fixer's time at or before
/// the run, often one a slow merge queue let pass before the close, would let triage queue the red again before the run reads
/// the fix, so the run replaces it; so does one that is no time (ar-11525).
fn proves_stamp(f: &Path, run: &str) -> Vec<(String, String)> {
    let own = store::field(f, "proves_at");
    let later = |o: &str| match (clock::from_utc_iso(o), clock::from_utc_iso(run)) {
        (Ok(o), Ok(r)) => o > r,
        _ => false,
    };
    let stamped = own == store::field(f, "proves_run") || !later(&own);
    pairs(&[
        ("proves_run", run),
        ("proves_at", if stamped { run } else { "" }),
    ])
}

fn close_stamp(c: &Call, who: &str) -> Result<i32, String> {
    let file = c.word(0, "an item file")?;
    let f = Path::new(file);
    if c.flag("--held").is_none() {
        return Err("close-stamp: the caller holds the exclusive lock (--held)".into());
    }
    let status = c.need("--status")?;
    let at = |name: &str| c.flag(name).unwrap_or("");
    let (why, end) = (at("--why"), at("--end"));
    let (more, drop) = match status {
        "cancelled" => stamp_cancelled(why, at("--as"), who),
        "failed" => stamp_failed(f, end, why, who),
        "ok" => {
            let (mut set, drop) = stamp_ok(f, end, why, phase_is_check(f, c.need("--glue")?));
            set.extend(proves_stamp(f, at("--proves-run")));
            (set, drop)
        }
        s => {
            return Err(format!(
                "close-stamp: --status is ok, failed or cancelled, not {s}"
            ))
        }
    };
    let mut set = pairs(&[
        ("status", status),
        ("finished", &clock::utc_z(clock::now())),
    ]);
    set.extend(more);
    Ok(match write_header(f, &set, &drop) {
        Ok(()) => 0,
        Err(e) => refuse(
            &format!("could not stamp the close on {file}: {e}"),
            EX_IOERR,
        ),
    })
}

/// A cancel's flags refused: a --why of two lines, a drop --as with no --why to drop its row with, and
/// a session's or script's cancel with no reason.
pub(super) fn cancel_refusal(why: &str, as_: &str, who: &str) -> Option<String> {
    if why.contains('\n') {
        Some("--why is one line".into())
    } else if !as_.is_empty() && why.is_empty() {
        Some(format!(
            "--as {as_} drops the item's board row with its --why: give --why \"<what did it, or what it duplicates>\""
        ))
    } else if why.is_empty() && !who.is_empty() {
        Some("a drop or a move to cancelled from a session or script needs --why \"<reason>\": agent-queue drop <slug> --why \"<reason>\" (or --dup-of <live twin> | --done-by <owner/repo#N> with the --why); who dropped it and why stay on the item".into())
    } else {
        None
    }
}

/// A session's or script's cancel of an item with a board row that says nothing ending the row: no
/// --as, and no --ask or --quote (the human's words, which fleet-dispatch reap also drops the row on).
/// Reap reads such a cancel as a failed run and hands the row back, so the next fill started work that
/// was moot or owned elsewhere (ar-8161: validate items cancelled for a moved head, re-promoted 11-28 to
/// 12-05). The human at a terminal or the Queue tab is not held.
pub(super) fn row_refusal(f: &str, as_: &str, words: &str, who: &str) -> Option<String> {
    if !as_.is_empty() || !words.is_empty() || who.is_empty() {
        return None;
    }
    let row = hold::item_row(f);
    if row.is_empty() {
        return None;
    }
    let slug = store::field(Path::new(f), "slug");
    Some(format!(
        "{slug} works board row {row}, and a plain drop hands that row back to run again: --as done|duplicate|moot --why \"<what did it, what it duplicates, or why it is no longer needed>\" drops the row; to hand it back behind what holds it, agent-queue return {slug} --why \"<why>\" --gate <tag> (owned by another item: --gate after/<that item's row id>)"
    ))
}

/// The reason with the ask or the human's words that settled it, one space between parts.
pub(super) fn cancel_why(why: &str, ask: &str, quote: &str) -> String {
    let ask = (!ask.is_empty()).then(|| format!("(ask {ask})"));
    let quote = (!quote.is_empty()).then(|| format!("(the human: '{quote}')"));
    [Some(why.to_string()), ask, quote]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::super::cli::QueueCall;
    use super::super::cli::SWITCHES;
    use super::*;
    use fleet_base::test_util::{write, Scratch};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// The queue at `<scratch>/q`, a plan at `<scratch>/mp.md` whose list is `mp.md.json`, a glue entry
    /// that prints it, and kinds.json with `report` ending in a report.
    struct World {
        s: Scratch,
        plan: String,
        glue: String,
    }

    fn world(name: &str) -> World {
        let s = Scratch::new(name);
        let plan = s.0.join("mp.md");
        write(&plan, "# mp\n");
        let glue = s.0.join("bin/agent-queue");
        write(&glue, "#!/bin/sh\ncat \"$3.json\"\n");
        fs::set_permissions(&glue, fs::Permissions::from_mode(0o755)).unwrap();
        write(&s.0.join("kinds.json"), r#"{"report":{"exit":"report"}}"#);
        World {
            plan: plan.display().to_string(),
            glue: glue.display().to_string(),
            s,
        }
    }

    impl World {
        fn q(&self) -> PathBuf {
            self.s.0.join("q")
        }

        /// The plan's lines as `(state, name, n)`.
        fn lines(&self, ls: &[(&str, &str, u32)]) {
            let items: Vec<String> = ls
                .iter()
                .map(|(st, name, n)| format!(r#"{{"state":"{st}","name":"{name}","n":{n}}}"#))
                .collect();
            write(
                Path::new(&format!("{}.json", self.plan)),
                &format!("[{}]", items.join(",")),
            );
        }

        fn item(&self, state: &str, slug: &str, head: &str, body: &str) -> String {
            let f = self.q().join(format!("{state}/20261206-100000-{slug}.md"));
            write(&f, &format!("slug: {slug}\n{head}---\n{body}\n"));
            f.display().to_string()
        }

        /// The exit of the op on `args` with the common flags, closed by `who`.
        fn exit(&self, who: &str, args: &[&str]) -> i32 {
            let mut v: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let kinds = self.s.0.join("kinds.json").display().to_string();
            v.extend(["--dir".into(), self.q().display().to_string()]);
            if args[0].starts_with("close-") {
                v.extend(["--glue".into(), self.glue.clone()]);
            }
            if args[0] == "close-stamp" {
                v.push("--held".into());
            }
            if args[0] == "close-check" {
                v.extend([
                    "--kinds".into(),
                    kinds,
                    "--unrated".into(),
                    "landed_by_other".into(),
                ]);
            }
            let c = Call::parse(&v, &SWITCHES).unwrap();
            c.owned(&OPS).unwrap().unwrap();
            op(&c, who).unwrap()
        }
    }

    fn head(f: &str, k: &str) -> String {
        store::field(Path::new(f), k)
    }

    fn heads(f: &str, keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| head(f, k)).collect()
    }

    #[test]
    fn a_close_ok_with_an_open_pr_or_a_validate_verdict_pending_is_refused() {
        let w = world("close-pr");
        let f = w.item("running", "a", "pr: o/r#1\n", "t");
        assert_eq!(
            w.exit("", &["close-check", &f, "--end", "", "--why", ""]),
            EX_NO
        );
        let f = w.item(
            "running",
            "b",
            "pr: o/r#1\nmerged: 2026-12-06T10:00:00Z\n",
            "t",
        );
        assert_eq!(w.exit("", &["close-check", &f]), 0);
        let f = w.item("running", "c", "open_pr: o/r#5\nvalidate: c-v\n", "t");
        w.item("queued", "c-v", "review_pr: O/R#5\n", "v");
        assert_eq!(w.exit("", &["close-check", &f]), EX_VALIDATE_OPEN);
        let f = w.item("running", "d", "open_pr: o/r#5\nvalidate: d-v\n", "t");
        w.item("queued", "d-v", "review_pr: o/other#9\n", "v");
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "a validate item of another PR is no verdict on this one"
        );
        let f = w.item("running", "e", "open_pr: o/r#5\nvalidate: gone\n", "t");
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "a validate item that is gone holds nothing"
        );
    }

    #[test]
    fn a_phase_item_closes_ok_only_once_its_box_is_ticked() {
        let w = world("close-phase");
        w.lines(&[
            ("open", "P1 build it", 1),
            ("done", "P2 rows (no PR: board only)", 2),
        ]);
        let head1 = format!("plan: {}\nphases: 1\n", w.plan);
        let f = w.item("running", "p1", &head1, "t");
        assert_eq!(w.exit("", &["close-check", &f]), EX_PHASE_OPEN);
        let f = w.item("running", "p1r", &format!("{head1}report: r.md\n"), "t");
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "a report is the phase's output"
        );
        let brief = format!("Phase 1 of the plan {}: build it", w.plan);
        let f = w.item("running", "pb", "", &brief);
        assert_eq!(
            w.exit("", &["close-check", &f]),
            EX_PHASE_OPEN,
            "the brief names the phase"
        );
        let f = w.item(
            "running",
            "p2",
            &format!("plan: {}\nphases: 2\n", w.plan),
            "t",
        );
        assert_eq!(
            w.exit("s1", &["close-check", &f]),
            0,
            "a no-PR phase owes no why: it closes as a check"
        );
        let rowed = format!("plan: {}\nphases: 1\nrow: p:zz-9\n", w.plan);
        let f = w.item("running", "pk", &rowed, "t");
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "a row no line carries judges nothing"
        );
    }

    #[test]
    fn a_phase_item_is_refused_while_any_of_its_boxes_is_open_and_no_pr_landed() {
        let w = world("close-phases");
        w.lines(&[
            ("open", "P1 build it", 1),
            ("done", "P2 rows (no PR: board only)", 2),
        ]);
        let head1 = format!("plan: {}\nphases: 1\n", w.plan);
        let two = format!("Phases 1 and 2 of the plan {}: build it", w.plan);
        let f = w.item("running", "pt", "", &two);
        assert_eq!(
            w.exit("", &["close-check", &f]),
            EX_PHASE_OPEN,
            "one open phase of two refuses"
        );
        let landed = format!("{head1}pr: o/r#12\nmerged: 0123abcd\n");
        let f = w.item("running", "pm", &landed, "t");
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "an open box with a landed PR closes"
        );
        let head_gone = format!("plan: {}.gone\nphases: 1\n", w.plan);
        let f = w.item("running", "pg", &head_gone, "t");
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "a plan that is gone is not judged"
        );
    }

    #[test]
    fn a_split_row_excuses_its_open_phase_only_with_the_stamp_and_an_open_child() {
        let parent = |m: &str| {
            board::parse(&format!(
                r#"{{"rows":[{{"id":"p5","state":"done","marker":"{m}"}}]}}"#
            ))
            .unwrap()
        };
        let kids = |st: &str, tag: &str| {
            board::parse(&format!(
                r#"{{"rows":[{{"id":"ar-1","state":"{st}","tags":["{tag}"]}}]}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            split_ids(&parent("id:p5 dropped: split -> ar-1, ar-2 <!-- x -->")),
            ["ar-1", "ar-2"]
        );
        assert_eq!(
            split_ids(&parent(
                "id:p5 dropped: split -> ar-1, ar-2 closed:2026-12-18"
            )),
            ["ar-1", "ar-2"]
        );
        assert!(split_ids(&parent("id:p5 filed:2026-12-17")).is_empty());
        assert!(kid_open(&kids("open", "from/UCP-p5"), "ucp-p5"));
        assert!(kid_open(&kids("doing", "from/ucp-p5"), "ucp-p5"));
        assert!(!kid_open(&kids("done", "from/ucp-p5"), "ucp-p5"));
        assert!(!kid_open(&kids("open", "from/other"), "ucp-p5"));
    }

    #[test]
    fn a_verify_closes_ok_only_once_a_gap_of_its_epic_is_filed() {
        let w = world("close-verify");
        let f = w.item(
            "running",
            "v",
            "title: check(epics): verify GM-5 ranked matches\n",
            "t",
        );
        assert_eq!(verify_epic(Path::new(&f)).as_deref(), Some("gm-5"));
        let f = w.item("running", "x", "title: fix(ui): verify gm-5 by hand\n", "t");
        assert_eq!(
            verify_epic(Path::new(&f)),
            None,
            "only a check(epics) title is a verify"
        );
        let feed = |rows: &str, inbox: &str| {
            board::parse(&format!(
                r#"{{"rows":[{rows}],"inbox":{{"lines":[{inbox}]}}}}"#
            ))
            .unwrap()
        };
        let row = |st: &str, text: &str, tag: &str| {
            format!(r#"{{"id":"gm-9","state":"{st}","text":"{text}","tags":["{tag}"]}}"#)
        };
        assert!(epic_gap_filed(
            &feed(&row("open", "fix(ui): lobby", "of/GM-5"), ""),
            "gm-5"
        ));
        assert!(epic_gap_filed(
            &feed("", r#"{"raw":"- [ ] fix(ui): lobby #of/gm-5 #size/s"}"#),
            "gm-5"
        ));
    }

    #[test]
    fn no_closed_own_or_other_epic_row_reads_as_a_gap() {
        let feed = |rows: &str, inbox: &str| {
            board::parse(&format!(
                r#"{{"rows":[{rows}],"inbox":{{"lines":[{inbox}]}}}}"#
            ))
            .unwrap()
        };
        let row = |st: &str, text: &str, tag: &str| {
            format!(r#"{{"id":"gm-9","state":"{st}","text":"{text}","tags":["{tag}"]}}"#)
        };
        // NEGATIVE CONTROLS: a closed gap, the verify's own row, another epic and a longer id are no gap
        assert!(!epic_gap_filed(
            &feed(&row("done", "fix(ui): lobby", "of/gm-5"), ""),
            "gm-5"
        ));
        assert!(!epic_gap_filed(
            &feed(&row("doing", "check(epics): verify gm-5 x", "of/gm-5"), ""),
            "gm-5"
        ));
        assert!(!epic_gap_filed(
            &feed(&row("open", "fix(ui): lobby", "of/gm-50"), ""),
            "gm-5"
        ));
        assert!(!epic_gap_filed(
            &feed("", r#"{"raw":"- [ ] fix(ui): x #of/gm-5-b"}"#),
            "gm-5"
        ));
        assert!(
            !names_epic("#prof/gm-5", "gm-5"),
            "the tag must start at of/"
        );
        assert!(
            names_epic("fix: x\t(#of/gm-5).", "gm-5"),
            "a tab, bracket or stop is no part of the tag"
        );
        assert!(!names_epic("#of/gm-5_b", "gm-5"));
        assert!(
            !epic_gap_filed(
                &feed(
                    "",
                    r#"{"raw":"- [ ] check(epics): verify gm-5 x #of/gm-5"}"#
                ),
                "gm-5"
            ),
            "the verify's own story row waiting in an Inbox is no gap"
        );
    }

    #[test]
    fn verify_open_refuses_only_an_open_epic_with_no_gap_filed() {
        let w = world("close-verify-open");
        let notes = w.s.0.join("bin/notes");
        write(
            &notes,
            "#!/bin/sh\ncase \"$*\" in *--id*) cat \"$0.id\" ;; *) cat \"$0.feed\" ;; esac\n",
        );
        fs::set_permissions(&notes, fs::Permissions::from_mode(0o755)).unwrap();
        let (n, ns) = (notes.display().to_string(), |e: &str| {
            format!("{}.{e}", notes.display())
        });
        let epic =
            |st: &str| format!(r#"{{"rows":[{{"id":"gm-5","type":"epic","state":"{st}"}}]}}"#);
        let f = w.item(
            "running",
            "v",
            "title: check(epics): verify gm-5 ranked\n",
            "t",
        );
        let f = Path::new(&f);
        write(Path::new(&ns("id")), &epic("open"));
        write(
            Path::new(&ns("feed")),
            r#"{"rows":[],"inbox":{"lines":[]}}"#,
        );
        let m = verify_open(&n, f, "v").expect("an open epic with no gap is refused");
        assert!(m.contains("epic gm-5, which is still open"), "{m}");
        write(
            Path::new(&ns("feed")),
            r#"{"rows":[],"inbox":{"lines":[{"raw":"- [ ] fix(ui): lobby #of/gm-5"}]}}"#,
        );
        assert_eq!(
            verify_open(&n, f, "v"),
            None,
            "a gap in the outbox lets it close"
        );
        // NEGATIVE CONTROLS: a closed epic, an unreadable board, another item
        write(Path::new(&ns("feed")), r#"{"rows":[]}"#);
        write(Path::new(&ns("id")), &epic("done"));
        assert_eq!(verify_open(&n, f, "v"), None, "a closed epic is verified");
        write(Path::new(&ns("id")), "not json");
        assert_eq!(
            verify_open(&n, f, "v"),
            None,
            "an unreadable board judges nothing"
        );
        let g = w.item("running", "x", "title: fix(ui): verify gm-5\n", "t");
        write(Path::new(&ns("id")), &epic("open"));
        assert_eq!(verify_open(&n, Path::new(&g), "x"), None);
    }

    #[test]
    fn a_session_says_why_a_close_ok_opened_no_pr() {
        let w = world("close-why");
        let f = w.item("running", "w", "type: fix\n", "t");
        assert_eq!(w.exit("s1", &["close-check", &f]), EX_NO);
        assert_eq!(
            w.exit("", &["close-check", &f]),
            0,
            "the human at a terminal owes none"
        );
        assert_eq!(
            w.exit("s1", &["close-check", &f, "--why", "already fixed"]),
            0
        );
        let f = w.item("running", "r", "type: report\n", "t");
        assert_eq!(
            w.exit("s1", &["close-check", &f]),
            0,
            "a report kind never reads no-pr"
        );
        let f = w.item("running", "l", "type: fix\n", "t");
        assert_eq!(
            w.exit("", &["close-check", &f, "--end", "landed_by_other"]),
            EX_NO
        );
        assert_eq!(
            w.exit(
                "s1",
                &[
                    "close-check",
                    &f,
                    "--end",
                    "landed_by_other",
                    "--why",
                    "landed by o/r#3"
                ]
            ),
            0
        );
    }

    #[test]
    fn a_cancelled_close_stamps_who_why_and_as_in_one_write() {
        let w = world("close-stamp");
        let f = w.item("running", "c", "end_reason: waited\nclose_why: old\n", "t");
        let args = &[
            "close-stamp",
            &f,
            "--status",
            "cancelled",
            "--why",
            "moot (ask h2)",
            "--as",
            "moot",
        ];
        assert_eq!(w.exit("s1", args), 0);
        let keys = [
            "status",
            "cancelled_by",
            "cancel_why",
            "cancel_as",
            "end_reason",
            "close_why",
        ];
        assert_eq!(
            heads(&f, &keys),
            ["cancelled", "s1", "moot (ask h2)", "moot", "", ""]
        );
        assert!(!head(&f, "finished").is_empty());
    }

    #[test]
    fn a_failed_close_always_says_why_and_how_its_run_ended() {
        let w = world("close-fail");

        let f = w.item("running", "f", "note: one; was: zero\n", "t");
        assert_eq!(
            w.exit(
                "s1",
                &["close-stamp", &f, "--status", "failed", "--why", "broke"]
            ),
            0
        );
        assert_eq!(
            (head(&f, "note"), head(&f, "end_reason")),
            ("broke; was: zero".into(), "failed".into())
        );
        let f = w.item("running", "g", "", "t");
        assert_eq!(w.exit("s1", &["close-stamp", &f, "--status", "failed"]), 0);
        assert_eq!(head(&f, "note"), format!("{NO_REASON} (s1)"));
        let f = w.item("running", "h", "from: canary\n", "t");
        assert_eq!(
            w.exit("", &["close-stamp", &f, "--status", "failed", "--end", ""]),
            0
        );
        assert_eq!(
            (head(&f, "note"), head(&f, "end_reason")),
            (NO_REASON.into(), "".into())
        );
        let f = w.item("running", "i", "", "t");
        assert_eq!(
            w.exit(
                "",
                &["close-stamp", &f, "--status", "failed", "--end", "crashed"]
            ),
            0
        );
        assert_eq!(
            (head(&f, "note"), head(&f, "end_reason")),
            ("".into(), "crashed".into())
        );
        // ar-8501, ar-9031: a note the session wrote, or an end the run recorded, is left as it is.
        let f = w.item("running", "j", "note: session x ended\n", "t");
        assert_eq!(w.exit("", &["close-stamp", &f, "--status", "failed"]), 0);
        assert_eq!(head(&f, "note"), "session x ended");
        let f = w.item("running", "k", "end_reason: limit\n", "t");
        assert_eq!(w.exit("", &["close-stamp", &f, "--status", "failed"]), 0);
        assert_eq!(
            (head(&f, "note"), head(&f, "end_reason")),
            ("".into(), "limit".into())
        );
    }

    #[test]
    fn an_ok_close_keeps_its_why_and_types_a_check_phase() {
        let w = world("close-ok");
        w.lines(&[("done", "P2 rows (no PR: board only)", 2)]);
        let f = w.item(
            "running",
            "k",
            &format!("plan: {}\nphases: 2\nend_reason: x\n", w.plan),
            "t",
        );
        assert_eq!(
            w.exit(
                "s1",
                &["close-stamp", &f, "--status", "ok", "--why", "rows filed"]
            ),
            0
        );
        let keys = ["type", "close_why", "end_reason"];
        assert_eq!(heads(&f, &keys), ["check", "rows filed", ""]);
        let f = w.item("running", "l", "note: earlier\n", "t");
        let args = &[
            "close-stamp",
            &f,
            "--status",
            "ok",
            "--why",
            "landed by o/r#3",
            "--end",
            "landed_by_other",
        ];
        assert_eq!(w.exit("s1", args), 0);
        let keys = ["type", "note", "end_reason", "close_why"];
        assert_eq!(
            heads(&f, &keys),
            ["", "landed by o/r#3; was: earlier", "landed_by_other", ""]
        );
    }

    #[test]
    fn an_ok_close_stamps_its_cronjobs_run_and_keeps_only_a_fixers_later_time() {
        const RUN: &str = "2026-12-23T03:20:00Z";
        let w = world("close-proves");
        for (i, (head, status, run, want)) in [
            ("", "ok", RUN, [RUN, RUN]),
            // the fixer's own time, later than the job's run, stays, the run beside it
            (
                "proves_at: 2026-12-29T04:00:00Z\n",
                "ok",
                RUN,
                ["2026-12-29T04:00:00Z", RUN],
            ),
            // a fixer's time a slow merge queue let pass before the close gives way to the job's next run (ar-11525)
            ("proves_at: 2026-12-22T09:00:00Z\n", "ok", RUN, [RUN, RUN]),
            // an earlier close's stamp is taken afresh
            (
                "proves_at: 2026-12-22T03:20:00Z\nproves_run: 2026-12-22T03:20:00Z\n",
                "ok",
                RUN,
                [RUN, RUN],
            ),
            ("", "ok", "", ["", ""]),
            ("", "failed", RUN, ["", ""]),
        ]
        .into_iter()
        .enumerate()
        {
            let f = w.item("running", &format!("p{i}"), head, "t");
            let args = &["close-stamp", &f, "--status", status, "--proves-run", run];
            assert_eq!(w.exit("s1", args), 0);
            assert_eq!(heads(&f, &["proves_at", "proves_run"]), want, "case {i}");
        }
    }

    #[test]
    fn the_lane_note_leaves_out_the_no_reason_placeholder() {
        let w = world("close-lane");
        let f = w.item("done", "a", &format!("note: {NO_REASON} (s1)\n"), "t");
        assert_eq!(lane_note(Path::new(&f)), "");
        let g = w.item("done", "b", "note: the gate was red\n", "t");
        assert_eq!(lane_note(Path::new(&g)), "the gate was red");
        assert_eq!(
            fail_note(Path::new(&f), "", "", "s1"),
            None,
            "a note already there says why"
        );
        assert_eq!(
            fail_note(Path::new(&f), "", "broke", "s1"),
            Some(format!("broke; was: {NO_REASON} (s1)"))
        );
    }

    #[test]
    fn a_cancel_says_why_and_ends_its_row() {
        assert_eq!(
            cancel_refusal("a\nb", "", ""),
            Some("--why is one line".into())
        );
        assert!(cancel_refusal("", "moot", "").is_some());
        assert!(cancel_refusal("", "", "s1").is_some());
        assert_eq!(
            cancel_refusal("", "", ""),
            None,
            "the human at a terminal owes no reason"
        );
        assert_eq!(cancel_why("moot", "h2", ""), "moot (ask h2)");
        assert_eq!(
            cancel_why("", "", "NO CANCEL IT"),
            "(the human: 'NO CANCEL IT')"
        );
        let w = world("close-cancel");
        let f = w.item("running", "r", "row: agent-runtime:ar-1\n", "t");
        assert!(row_refusal(&f, "", "", "s1").is_some());
        assert_eq!(row_refusal(&f, "moot", "", "s1"), None);
        assert_eq!(row_refusal(&f, "", "", ""), None, "the human at a terminal");
        assert_eq!(row_refusal(&f, "", "h2", "s1"), None, "an ask settled it");
    }
}
