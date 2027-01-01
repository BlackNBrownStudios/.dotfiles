//! What an add, a return, a start and a triage write or refuse around the gates: the board gate tags an
//! item's holds become (pending_gates), the holds an add waits on (add_gates, board_gates), the
//! refusals of an unknown `after:` slug (check_after) and of a start that still waits (start_gate), the
//! rows a gate is written to (gate_row) and re-pointed at once triage filed their prerequisite
//! (outbox_filed). Each is a function of the queue and the board; the verbs that call them are bash.

use super::add::Setting;
use super::board::{self, Row, NOTES};
use super::events::{self, Ask};
use super::gate::{find_item, own_prs, Engine, State};
use super::gatetag::Gate;
use super::hold::{self, has_word, Eval, World};
use super::{store, tags, waitpath};
use std::path::Path;
use std::process::{Command, Stdio};

/// Whether `prog` is on the PATH, as `command -v` finds it.
pub(crate) fn on_path(prog: &str) -> bool {
    crate::which(prog).is_some()
}

/// A hashtag's characters: letters, digits and `_ . / -`, at least one.
fn hashtag(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
}

/// What `pending_gates` reads besides the queue: the item and what it waits on.
pub struct Pending<'a> {
    pub slug: &'a str,
    pub after: &'a str,
    pub tags: &'a str,
    /// The slugs this return closes, space-padded: an `after:` on one has no row to wait on.
    pub chain: &'a str,
    /// The act a refusal names: `return`, or `hold` for an add.
    pub verb: &'a str,
    /// AQ_KEEP_AFTER: the failed items settle-after keeps, whose row runs again.
    pub keep_after: &'a str,
    /// OWN_PR_SET: the PRs the same `set` writes.
    pub own_pr_set: &'a str,
}

/// The board row id a `<board>:<id>` reference names: what follows its first `:`.
pub(crate) fn row_id(row: &str) -> &str {
    row.split_once(':').map_or(row, |(_, r)| r)
}

/// The board gate tags (space-separated) for what an item still waits on, so its row waits on the board
/// for the same: each live `after:` slug as `after/<its row's id>`, and each hold tag holding it now. An
/// `ask:` tag goes back answered or not, so the human's answer still reaches the work when the row is
/// promoted again. An `after:` slug that closed ok is met, and one that closed otherwise is the dead
/// cause the return settles, so neither goes, but the failed item a settle-after return keeps goes as
/// `after/<its row's id>`, since that row runs again. A validate item goes as `pr/<the PR it reviews>` until
/// that PR merges: it has no row, and its close is no merge (ar-11105). Nor does an `after:` item with no row that is in
/// the chain: it closes here undelivered. Refuses a hold with no board form, or any other `after:` item
/// with no row.
pub fn pending_gates(w: &World, p: &Pending) -> Result<String, String> {
    let mut e = Eval::new(w);
    let mut out = after_gates(w, &mut e, p)?;
    out.extend(tag_gates(w, &mut e, p)?);
    Ok(out.join(" "))
}

/// The refusal for an `after:` item with no board row to wait on.
fn no_row(p: &Pending, s: &str) -> String {
    let slug = p.slug;
    if p.verb == "return" {
        format!("cannot return {slug}: it waits on {s}, which has no board row for its row to wait on (#after/<row-id>); return {s}, which takes {slug} back with it, or set {slug} after= without it")
    } else {
        format!("cannot hold {slug} on the board: it waits on {s}, which has no board row for its row to wait on (#after/<row-id>); give {s} a row (agent-queue set {s} row=<board>:<id>), or add {slug} without --after {s}")
    }
}

/// One `after/<row id>` gate for each `after:` slug still live or kept by a settle-after return, or the
/// `pr/` gate of a review's PR; a board row's id no item has as its slug is that row's gate, dropped or not:
/// the board settles a dead gate.
fn after_gates(w: &World, e: &mut Eval, p: &Pending) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let own = own_prs(&w.dir, p.slug, p.own_pr_set)?;
    for s in p.after.split_whitespace() {
        let st = e.after_status(s);
        if matches!(st.as_str(), "" | "ok") && !p.chain.contains(&format!(" {s} ")) {
            // One closed unmerged goes too: the board settles that gate (fleet-dispatch status.sh).
            let open = e.unmerged_review(s, &own);
            if let Some(g) = open.and_then(|(r, _)| tags::row_gate(&Gate::Pr(r).board(), None)) {
                out.push(g);
                continue;
            }
        }
        let g = if st.is_empty() || st == hold::ROW_DROPPED {
            find_item(&w.dir, s)?
        } else if has_word(p.keep_after, s) {
            store::latest_done(&w.dir, s)
        } else {
            continue;
        };
        let row = match g {
            Some(f) => hold::item_row(&f.display().to_string()),
            None if names_row(&w.dir, s)? => s.to_string(),
            None => String::new(),
        };
        if row.is_empty() && p.chain.contains(&format!(" {s} ")) {
            continue;
        }
        if row.is_empty() {
            return Err(no_row(p, s));
        }
        let id = row_id(&row);
        if !hashtag(id) {
            return Err(format!("cannot {} {}: it waits on {s}, whose row id '{id}' has no board form (a hashtag is letters, digits and _ . / -)", p.verb, p.slug));
        }
        out.push(format!("after/{id}"));
    }
    Ok(out)
}

/// Whether a tag goes back to the row as a gate: false for a gate on the item's own PR or on an ask that
/// does not exist, which are dropped with a line saying so. `desk:` is no gate either.
fn tag_gate(w: &World, e: &mut Eval, p: &Pending, t: &str, attag: &str) -> Result<bool, String> {
    match Gate::parse(t) {
        // A return strips a gate on the item's own PR: its row would wait on the merge of the work it
        // is about to restart, and never start (ar-4042).
        Some(Gate::Pr(r)) => {
            if own_prs(&w.dir, p.slug, p.own_pr_set)?
                .split_whitespace()
                .any(|o| o.eq_ignore_ascii_case(&r))
            {
                eprintln!(
                    "agent-queue: {}: dropped {t} from the gates, it is the item's own PR",
                    p.slug
                );
                return Ok(false);
            }
        }
        // A gate on an ask that does not exist waits on nothing anyone can answer.
        Some(Gate::Ask(spec)) => {
            if e.ask_pending(&spec) == "no such ask" {
                eprintln!(
                    "agent-queue: {}: dropped {t} from the gates, no agent-ask has that id",
                    p.slug
                );
                return Ok(false);
            }
            return Ok(true);
        }
        Some(_) => {}
        None => return Ok(false),
    }
    // Judged with the item's at/ date, as a nightly is judged: on that night.
    let tags = if attag.is_empty() {
        t.to_string()
    } else {
        format!("{t} {attag}")
    };
    Ok(e.hold("", &tags, "", "", false).why.starts_with(t))
}

/// The board gate of each hold tag holding the item now, and the desk rank beside a held `hold/`.
fn tag_gates(w: &World, e: &mut Eval, p: &Pending) -> Result<Vec<String>, String> {
    let (attag, day) = p
        .tags
        .split_whitespace()
        .rev()
        .find_map(|t| match Gate::parse(t) {
            Some(Gate::Moment(m)) => Some((t, m[..10].to_string())),
            _ => None,
        })
        .map_or(("", None), |(t, d)| (t, Some(d)));
    let fix = if p.chain.is_empty() {
        "pass --tags without it".to_string()
    } else {
        format!("set {} tags= without it first", p.slug)
    };
    let (mut out, mut desk) = (Vec::new(), String::new());
    for t in p.tags.split_whitespace() {
        if t.starts_with("desk:") && t.len() > 5 {
            // Not a gate: the rank its hold: gives it among the desk's waiters, which promote puts back.
            desk = format!("desk/{}", &t[5..]);
            continue;
        }
        // A stored colon gate is refused, never dropped: dropped, the row would start ungated.
        if let Some(why) = tags::retired_colon(t) {
            return Err(format!("cannot {} {}: {why}; {fix}", p.verb, p.slug));
        }
        if !tag_gate(w, e, p, t, attag)? {
            continue;
        }
        let Some(gb) = tags::row_gate(t, day.as_deref()) else {
            return Err(format!("cannot {} {}: its hold {t} has no board form (a hashtag is letters, digits and _ . / -); {fix}", p.verb, p.slug));
        };
        out.push(gb);
    }
    if !desk.is_empty() && out.iter().any(|g| g.starts_with("hold/")) {
        out.push(desk);
    }
    Ok(out)
}

/// What an add waits on: its `after:` words that are items, the ones that are open board rows, and the
/// hold its own `after:` and tags put on it.
#[derive(Debug, Default, PartialEq)]
pub struct AddGates {
    /// The item slugs of `after`.
    pub items: String,
    /// Each `after` word that is an open row's id, no item's slug, whose gate is still pending, and
    /// each `outbox/<slug>` whose line still waits for triage.
    pub rows: String,
    /// What the item's own `after:` and tags hold it on now; empty when it can start.
    pub hold: String,
}

/// `^[a-z0-9]+-[0-9]+$`: the shape of a board row's id.
pub(crate) fn row_shaped(s: &str) -> bool {
    s.split_once('-').is_some_and(|(a, b)| {
        !a.is_empty()
            && a.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && !b.is_empty()
            && b.bytes().all(|c| c.is_ascii_digit())
    })
}

/// Whether no item, live or finished, has the slug `s`.
fn no_item(dir: &Path, s: &str) -> Result<bool, String> {
    Ok(find_item(dir, s)?.is_none() && store::done_status(dir, s).is_none_or(|d| d.is_empty()))
}

/// Whether an `after:` word is a board row's id: row_shaped, and no item has it as its slug (an item wins).
fn names_row(dir: &Path, s: &str) -> Result<bool, String> {
    Ok(row_shaped(s) && no_item(dir, s)?)
}

/// The state of the board row the `after` word `s` names, none when it names an item. Refuses a row that
/// never closes done: dropped, or on no board.
fn after_row(w: &World, s: &str) -> Result<Option<(State, String)>, String> {
    if !names_row(&w.dir, s)? {
        return Ok(None);
    }
    match Engine::row_state(w, s) {
        (State::Dead, why) => Err(format!("--after {s}: {why}")),
        line => Ok(Some(line)),
    }
}

/// An add the queue takes waits on `hold` in queued/; one that waits on a board row is filed as its row,
/// off the queue until it can start, gated `#after/<id>` (board_gates); a queued item set to wait on a row
/// stays in queued/ (check_set_after). A wait on a follow-up that is still
/// only an outbox line (`--after outbox/<slug>`, the `#from/<slug>` of that line) is filed the same way,
/// gated `#outbox/<slug>`, which triage's filing swaps for `#after/<its row>` (outbox_filed); a landing
/// held on its red's fix waits there, never started into review (ar-9763). A row that missed the swap
/// (triage filed the fix first, or between this check and the filing) reads its gate dead, which
/// dispatch's route moves onto the open rows filed `#from/<slug>` (outbox_copy, ar-8441). Refuses a hold that never
/// releases. `rows_filed`: the rows `add --plan` just filed, open with no board read to say so. `prs`: the
/// PRs the add works (its --pr, and those its headline lands).
pub fn add_gates(
    w: &World,
    slug: &str,
    after: &str,
    tags: &str,
    rows_filed: &str,
    prs: &str,
) -> Result<AddGates, String> {
    let (mut items, mut rows) = (Vec::new(), Vec::new());
    for s in after.split_whitespace() {
        if let Some(from) = s.strip_prefix("outbox/") {
            let l = Engine::new(w).line(s).ok_or("gate: no line")?;
            if l.state != State::Pending {
                return Err(format!(
                    "--after {s}: no line from {from} waits in the outbox or an inbox, so no filing would gate this add: pass --after <its row> once triage has filed it, or file the follow-up with #from/{from} first"
                ));
            }
            rows.push(s);
            continue;
        }
        // A row this add just filed is that row's gate unless a live item holds its id: a finished item,
        // returned to the row, would read as a dead after.
        if row_shaped(s) && has_word(rows_filed, s) && find_item(&w.dir, s)?.is_none() {
            rows.push(s);
            continue;
        }
        match after_row(w, s)? {
            None => items.push(s),
            Some((State::Pending, _)) => rows.push(s),
            // A wait that is over with its row still open says why; a done row has nothing to say.
            Some((_, why)) if !why.is_empty() => eprintln!("agent-queue: {slug}: {why}"),
            Some(_) => {}
        }
    }
    let items = items.join(" ");
    check_after(&w.dir, "", &items, slug)?;
    let h = Eval::new(w).owning(prs).hold(&items, tags, "", "", false);
    if h.dead {
        return Err(format!("{slug} would never start: {}", h.why));
    }
    Ok(AddGates {
        items,
        rows: rows.join(" "),
        hold: h.why,
    })
}

/// The board gate tags of an add filed as its board row: pending_gates for the hold it waits on, plus
/// `after/<id>` for each row and each `outbox/<slug>` as given.
pub fn board_gates(w: &World, p: &Pending, held: bool, rows: &str) -> Result<String, String> {
    let mut gates = if held {
        pending_gates(w, p)?
    } else {
        String::new()
    };
    for s in rows.split_whitespace() {
        if !gates.is_empty() {
            gates.push(' ');
        }
        if s.starts_with("outbox/") {
            gates.push_str(s);
        } else {
            gates.push_str(&format!("after/{s}"));
        }
    }
    Ok(gates)
}

/// Refuse an `after:` slug no item has, one naming the item itself, or one that waits on the item through
/// other active items and the open rows' `after/` gates on the board of `profile` (a cycle), since none of these
/// ever releases. An empty `own` skips the item checks.
pub fn check_after(dir: &Path, profile: &str, slugs: &str, own: &str) -> Result<(), String> {
    // gate: aq-check-after
    check_add_after(dir, profile, slugs, &waitpath::added(own, "", "", ""))
}

/// check_after for an add known by the names `own` (waitpath::added).
pub fn check_add_after(
    dir: &Path,
    profile: &str,
    slugs: &str,
    own: &[String],
) -> Result<(), String> {
    for s in slugs.split_whitespace() {
        check_wait(dir, s, own, false, || waitpath::cycle(dir, profile, s, own))?;
    }
    Ok(())
}

/// check_after for a `set` of `after:` on the item `own`, which also takes a board row's id: the item stays
/// in queued/ and Eval::after_status reads the row (ar-10810). Refuses a row that never closes done, and a wait
/// that leads back to `own` through the queue's items and the board's rows. An empty `own` skips that check.
pub fn check_set_after(w: &World, after: &str, own: &str) -> Result<(), String> {
    let f = find_item(&w.dir, own)?.map_or(String::new(), |f| f.display().to_string());
    let profile = hold::head(&f, "profile");
    let mut names = waitpath::names(&f);
    // The refusal shows the item by its slug.
    names.sort_by_key(|n| n != own);
    for s in after.split_whitespace() {
        let row = after_row(w, s)?.is_some();
        check_wait(&w.dir, s, &names, row, || {
            waitpath::cycle(&w.dir, &profile, s, &names)
        })?;
    }
    Ok(())
}

/// Refuse an `after:` word that names nothing (`row`: it is a board row's id), or the item `own` names, or one
/// whose wait leads back to it by `path`. A finished item waits on nothing.
fn check_wait(
    dir: &Path,
    s: &str,
    own: &[String],
    row: bool,
    path: impl FnOnce() -> Option<String>,
) -> Result<(), String> {
    if own.iter().any(|o| o == s) {
        return Err(format!("--after {s}: an item cannot wait on itself"));
    }
    if !row && no_item(dir, s)? {
        return Err(format!("--after {s}: no item has that slug"));
    }
    if !row && find_item(dir, s)?.is_none() {
        return Ok(());
    }
    path().map_or(Ok(()), |p| {
        let own = &own[0];
        Err(format!(
            "--after {s}: {own} would wait in a cycle ({p}), so none of them would ever start"
        ))
    })
}

/// A start by hand (add --running, move running of a queued item) waits on what holds the item, as the
/// queue does: a live or dead `after:` or a tag gate that is not clear refuses it, naming `fix`
/// (ar-3260). `item_file`: the queued item, for the stack check; none for an add, whose PRs `e` is told
/// (`Eval::owning`).
pub fn start_gate(
    mut e: Eval,
    slug: &str,
    after: &str,
    tags: &str,
    verb: &str,
    fix: &str,
    item_file: &str,
) -> Result<(), String> {
    // gate: aq-hold-for
    let h = e.hold(after, tags, "", item_file, false);
    if h.dead {
        return Err(format!("{slug} cannot {verb}: {}", h.why));
    }
    if !h.why.is_empty() {
        return Err(format!(
            "{slug} waits on {}, so it cannot {verb}: {fix}",
            h.why
        ));
    }
    if !h.cleared.is_empty() {
        eprintln!("agent-queue: {slug}: {}", h.cleared);
    }
    Ok(())
}

/// Why a queued item cannot start yet; empty when it can.
pub fn hold_reason(w: &World, file: &str) -> String {
    Eval::new(w)
        .hold(
            &hold::head(file, "after"),
            &hold::head(file, "tags"),
            file,
            "",
            false,
        )
        .why
}

/// The item's `after:` names that slug.
pub fn waits_on(file: &str, slug: &str) -> bool {
    has_word(&hold::head(file, "after"), slug)
}

/// agent-queue must not start the item itself: a normal or low one waits for a dispatch pass, which
/// starts the queue in priority order, so such work never jumps it (normal "waits its turn",
/// priority.md). Urgent and high start at once. The one place this rule lives.
pub fn waits_turn(slug: &str, priority: &str) -> Option<String> {
    matches!(priority, "normal" | "low").then(|| {
        format!(
            "agent-queue: {slug} is {priority} priority, so a dispatch pass starts it in its turn"
        )
    })
}

/// The dispatch hold a pass reads (fleet-dispatch's dispatch_hold: the dispatch stage's hold, or a
/// restore walk reopening sessions) keeps agent-queue from starting these items itself, at add or when
/// a start it asked for is taken (events.rs); a failing agent-hold holds. The stage's hold alone keeps no
/// `review`. The one place both check it.
pub fn dispatch_held(w: &World, slugs: &str, review: bool) -> Option<String> {
    let why = crate::stage_hold::dispatch_hold(&w.hold_bin, &["--no-caller"], review);
    (!why.is_empty()).then(|| {
        format!("agent-queue: no start while dispatch is held or a restore runs ({why}), so {slugs} stays queued for the next dispatch pass")
    })
}

/// Ask dispatch to start a just-queued item now (an event served on its write, fleet-dispatch-events.path and events.rs): a plan
/// session, the human's urgent ask (it waited up to a dispatch pass, ar-2944), what the human adds from
/// their own interactive session or with --want, and each queued phase of the human's urgent or high
/// --plan. Not a normal or low one (waits_turn), not one a hold keeps (hold_reason: a free desk resource
/// goes to its best-ranked waiter first), not under the dispatch hold. The caller holds no queue lock.
pub(super) fn start_at_add(s: &Setting, w: &World, file: &str, slug: &str, priority: &str) {
    if let Some(m) = waits_turn(slug, priority) {
        println!("{m}");
        return;
    }
    let h = hold_reason(w, file);
    if !h.is_empty() {
        println!("agent-queue: {slug} waits its turn ({h}), so a dispatch pass starts it");
        return;
    }
    if let Some(m) = dispatch_held(w, slug, store::is_review(Path::new(file))) {
        eprintln!("{m}");
        return;
    }
    match events::ask(s, &Ask::Start(slug.into())) {
        Ok(()) => println!("agent-queue: {slug} is asked to start now; if it cannot, it stays queued for the next dispatch pass"),
        Err(_) => eprintln!("agent-queue: {slug} could not be asked to start now, so it stays queued for the next dispatch pass"),
    }
}

/// `notes [--profile P] ptask <project> [--owner agent] <args>...`, its output dropped.
pub(super) fn ptask(prof: &str, project: &str, agent: bool, args: &[String]) -> bool {
    let mut c = Command::new(NOTES);
    if !prof.is_empty() {
        c.args(["--profile", prof]);
    }
    c.args(["ptask", project]);
    if agent {
        c.args(["--owner", "agent"]);
    }
    c.args(args);
    fleet_base::status(
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// [`ptask`] as the command to run by hand.
pub(super) fn ptask_hint(prof: &str, project: &str, agent: bool, args: &[String]) -> String {
    format!(
        "notes {}ptask {project} {} {}",
        if prof.is_empty() {
            String::new()
        } else {
            format!("--profile {prof} ")
        },
        if agent { "--owner agent" } else { "" },
        args.join(" ")
    )
}

/// Add these gate tags to the board row `row` (`<project>:<id>`) through notes, and when one is an
/// `after/`, `at/` or `ask/` gate move the row off the board into its sheet's `## Waiting` (`ptask
/// wait`; a started row stays put), where release-waiting puts it back once every gate clears. The
/// one place a held writer lands a gate, so no held row is left runnable on Tasks. The first of the
/// answer is the command to run by hand, for when notes fails: the second, whether it did not.
pub fn gate_row(row: &str, prof: &str, lane: &str, tags: &[String]) -> (String, bool) {
    let (project, id) = row.split_once(':').unwrap_or((row, row));
    let agent = lane.is_empty() || lane == "agent";
    let mut tag: Vec<String> = vec!["tag".into()];
    tag.extend(tags.iter().flat_map(|t| ["--add".to_string(), t.clone()]));
    tag.push(id.into());
    let waits = tags
        .iter()
        .any(|t| super::waiting::waiting_gate(t.trim_start_matches('#')));
    let wait: Vec<String> = vec!["wait".into(), id.into()];
    let hint = ptask_hint(prof, project, agent, &tag);
    let hint = if waits {
        format!("{hint} && {}", ptask_hint(prof, project, agent, &wait))
    } else {
        hint
    };
    let ok = on_path(NOTES)
        && ptask(prof, project, agent, &tag)
        && (!waits || ptask(prof, project, agent, &wait));
    (hint, ok)
}

/// What an outbox-filed call moved: one line each, and whether a row could not be moved.
pub struct Filed {
    pub moved: Vec<String>,
    pub failed: Vec<String>,
}

/// Triage filed the follow-up line `#from/<slug>` as row `<id>`: every open row gated `#outbox/<slug>` (a
/// row its session returned on that line) takes `#after/<id>` in its place (beside it while another
/// blocker line from `<slug>` still waits), so it starts once the prerequisite's row closes. `blocker`
/// says the line carried `board::BLOCKER_TAG`; an unmarked line while a marked one waits is a
/// nice-to-have and moves nothing (`board::outbox_regate`). A row never waits on its own id.
pub fn outbox_filed(
    slug: &str,
    reference: &str,
    prof: &str,
    blocker: bool,
) -> Result<Filed, String> {
    if !on_path(NOTES) {
        return Err("outbox-filed: no notes on PATH".into());
    }
    let b = board::read(NOTES, prof, &[]).ok_or("outbox-filed: notes board --json failed")?;
    let rid = row_id(reference);
    let mut out = Filed {
        moved: Vec::new(),
        failed: Vec::new(),
    };
    let Some(last) = board::outbox_regate(&b, slug, blocker) else {
        return Ok(out);
    };
    let gate = format!("outbox/{}", slug.to_ascii_lowercase());
    for r in b.rows.iter().filter(|r: &&Row| r.open()) {
        let Some(id) = r.id.as_deref().filter(|i| !i.is_empty() && *i != rid) else {
            continue;
        };
        if !r.tags.iter().any(|t| t.to_ascii_lowercase() == gate) {
            continue;
        }
        let mut args = vec!["tag".into(), "--add".into(), format!("after/{rid}")];
        if last {
            args.extend(["--remove".to_string(), format!("outbox/{slug}")]);
        }
        args.push(id.into());
        let agent = r.owner == "agent";
        let wait = ["wait".to_string(), id.to_string()];
        // Now held on #after/, it waits off the board like any gated row (gate_row).
        if ptask(&r.profile, &r.project, agent, &args)
            && ptask(&r.profile, &r.project, agent, &wait)
        {
            out.moved.push(format!("{}:{id} after/{rid}", r.project));
        } else {
            out.failed.push(format!(
                "agent-queue: row {id} on {} did not take #after/{rid} for #outbox/{slug}: {} && {}",
                r.project,
                ptask_hint(&r.profile, &r.project, agent, &args),
                ptask_hint(&r.profile, &r.project, agent, &wait),
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    /// A program at `p` that runs `body` under sh.
    pub fn script(p: &Path, body: &str) -> String {
        agent_core::exec_stub::write_exec(p, &format!("#!/bin/sh\n{body}\n"));
        p.display().to_string()
    }

    pub fn world(s: &Scratch) -> World {
        let d = &s.0;
        World {
            dir: d.join("q"),
            asks: d.join("asks"),
            hold_bin: script(&d.join("bin/agent-hold"), "case $1 in check) exit 0;; esac"),
            presence: script(&d.join("bin/presence"), "echo here"),
            schedules: script(&d.join("bin/schedules"), "exit 0"),
            cases: script(&d.join("bin/hub-cases"), "exit 1"),
            pr_cache: d.join("pr"),
            pr_ttl: 120,
            desk_start_min: 10,
            prio_words: ["urgent", "high", "normal", "low"]
                .map(String::from)
                .to_vec(),
            now: Some("2026-12-08T12:00".into()),
            glue: script(
                &d.join("bin/glue"),
                "case $2 in pr-state) echo OPEN;; *) exit 0;; esac",
            ),
            stale_pr: false,
        }
    }

    pub fn item(w: &World, state: &str, slug: &str, head: &str) -> String {
        let f = w.dir.join(state).join(format!("1-{slug}.md"));
        write(&f, &format!("slug: {slug}\n{head}---\nbrief\n"));
        f.display().to_string()
    }

    pub fn done(w: &World, slug: &str, status: &str, head: &str) {
        write(
            &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
            &format!("slug: {slug}\nstatus: {status}\n{head}finished: 2026-12-01T00:00:00Z\n---\n"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn pending<'a>(
        slug: &'a str,
        after: &'a str,
        tags: &'a str,
        chain: &'a str,
        verb: &'a str,
    ) -> Pending<'a> {
        Pending {
            slug,
            after,
            tags,
            chain,
            verb,
            keep_after: "",
            own_pr_set: "",
        }
    }

    #[test]
    fn a_live_after_goes_back_as_its_rows_gate_and_a_closed_ok_one_is_met() {
        let s = Scratch::new("pg-after");
        let w = world(&s);
        item(&w, "running", "a", "row: ar:ar-7\n");
        done(&w, "b", "ok", "row: ar:ar-8\n");
        done(&w, "c", "failed", "row: ar:ar-9\n");
        let g = |after: &str, keep: &str| {
            let mut p = pending("x", after, "", "", "return");
            p.keep_after = keep;
            pending_gates(&w, &p)
        };
        assert_eq!(g("a b c", "").unwrap(), "after/ar-7");
        assert_eq!(
            g("a b c", "c").unwrap(),
            "after/ar-7 after/ar-9",
            "a kept failure runs again"
        );
    }

    // ar-11105: a review has no row and closes ok on a fail, so its row waits on the PR.
    #[test]
    fn an_after_on_a_review_goes_back_as_the_gate_of_the_pr_until_it_merges() {
        let s = Scratch::new("pg-review");
        let w = world(&s);
        item(&w, "running", "live", "tags: validate\nreview_pr: o/r#6\n");
        done(&w, "v", "ok", "tags: validate\nreview_pr: o/r#7\n");
        let g = |own: &str| {
            let mut p = pending("x", "live v", "", "", "hold");
            p.own_pr_set = own;
            pending_gates(&w, &p)
        };
        assert_eq!(g("").unwrap(), "pr/o/r/6 pr/o/r/7");
        assert_eq!(g("o/r#7").unwrap(), "pr/o/r/6", "never on its own PR");
        write(&w.pr_cache.join("o_r_7"), "CLOSED\n");
        assert_eq!(g("").unwrap(), "pr/o/r/6 pr/o/r/7", "the board settles it");
        write(&w.pr_cache.join("o_r_7"), "MERGED\n");
        assert_eq!(g("").unwrap(), "pr/o/r/6");
    }

    #[test]
    fn a_ci_gate_goes_back_to_the_row_until_its_build_is_green() {
        let s = Scratch::new("pg-ci");
        let mut w = world(&s);
        let board = "ci/o/r/t.yml/0a1b2c3";
        let back = |w: &World, tags: &str| pending_gates(w, &pending("x", "", tags, "", "return"));
        assert_eq!(back(&w, &format!("ui {board}")).unwrap(), board);
        w.glue = script(&s.0.join("bin/glue-green"), "echo GREEN");
        w.pr_cache = s.0.join("pr-green");
        assert_eq!(back(&w, board).unwrap(), "");
    }

    #[test]
    fn an_after_with_no_row_refuses_unless_this_return_closes_it() {
        let s = Scratch::new("pg-norow");
        let w = world(&s);
        item(&w, "running", "a", "");
        let e = pending_gates(&w, &pending("x", "a", "", " x ", "return")).unwrap_err();
        assert!(
            e.starts_with("cannot return x: it waits on a, which has no board row"),
            "{e}"
        );
        let e = pending_gates(&w, &pending("x", "a", "", "", "hold")).unwrap_err();
        assert!(
            e.starts_with("cannot hold x on the board: it waits on a,"),
            "{e}"
        );
        assert_eq!(
            pending_gates(&w, &pending("x", "a", "", " a x ", "return")).unwrap(),
            ""
        );
        item(&w, "running", "b", "row: ar:a b\n");
        let e = pending_gates(&w, &pending("x", "b", "", "", "return")).unwrap_err();
        assert!(e.contains("row id 'a b' has no board form"), "{e}");
    }

    /// A world whose agent-hold holds every resource but `free`, and whose asks root has one pending ask.
    fn held_world(s: &Scratch) -> World {
        let mut w = world(s);
        w.hold_bin = script(
            &s.0.join("bin/agent-hold2"),
            r#"case $1 in check) [ "$2" = free ] && exit 0; echo "held: $2 by s1: why"; exit 1;; classes) printf 'triage\t5\tx\n';; esac"#,
        );
        write(&w.asks.join("pending/KxL6vp.md"), "status: pending\n");
        w
    }

    #[test]
    fn an_ask_that_does_not_exist_is_dropped_and_a_desk_tag_follows_a_hold() {
        let s = Scratch::new("pg-tags");
        let w = held_world(&s);
        let f = |tags: &str| pending_gates(&w, &pending("x", "", tags, "", "return")).unwrap();
        assert_eq!(f("ask/Zzzzzz"), "", "no agent-ask has that id");
        assert_eq!(
            f("ask/KxL6vp"),
            "ask/KxL6vp",
            "a real ask goes back, answered or not"
        );
        assert_eq!(
            f("ask/KxL6vp/hold/now"),
            "ask/KxL6vp/now",
            "a wait option is not carried to the row (ar-9073)"
        );
        assert_eq!(f("hold/busy desk:triage"), "hold/busy desk/triage");
        assert_eq!(f("hold/free desk:triage"), "", "no held hold, no desk rank");
        assert_eq!(f("desk:triage"), "");
    }

    #[test]
    fn a_hold_with_no_board_form_names_the_fix_and_never_the_chain() {
        let s = Scratch::new("pg-noform");
        let w = held_world(&s);
        let e = pending_gates(&w, &pending("x", "", "hold/a#b", "", "hold")).unwrap_err();
        assert_eq!(e, "cannot hold x: its hold hold/a#b has no board form (a hashtag is letters, digits and _ . / -); pass --tags without it");
        let e = pending_gates(&w, &pending("x", "", "hold/a#b", " y ", "return")).unwrap_err();
        assert!(e.ends_with("; set x tags= without it first"), "{e}");
    }

    #[test]
    fn a_stored_colon_gate_is_refused_and_never_dropped() {
        let s = Scratch::new("pg-colon");
        let w = held_world(&s);
        for t in [
            "ask:KxL6vp",
            "pr:o/r#7",
            "at:09:00",
            "hold:busy",
            "rbw:f/n",
            "nightly:r",
        ] {
            let e = pending_gates(&w, &pending("x", "", t, "", "return")).unwrap_err();
            assert!(
                e.starts_with(&format!(
                    "cannot return x: {t} is the retired colon spelling"
                )),
                "{e}"
            );
            assert!(e.ends_with("; pass --tags without it"), "{e}");
        }
        let e = pending_gates(&w, &pending("x", "", "ask:KxL6vp", " y ", "hold")).unwrap_err();
        assert!(e.ends_with("; set x tags= without it first"), "{e}");
    }

    #[test]
    fn check_after_refuses_itself_and_an_unknown_slug() {
        let s = Scratch::new("check-after");
        let w = world(&s);
        item(&w, "queued", "a", "");
        done(&w, "b", "ok", "");
        assert!(check_after(&w.dir, "", "a b", "x").is_ok());
        assert_eq!(
            check_after(&w.dir, "", "a x", "x").unwrap_err(),
            "--after x: an item cannot wait on itself"
        );
        assert_eq!(
            check_after(&w.dir, "", "a zz", "x").unwrap_err(),
            "--after zz: no item has that slug"
        );
        assert!(check_after(&w.dir, "", "", "").is_ok());
        done(&w, "blank", "", "");
        assert_eq!(
            check_after(&w.dir, "", "blank", "x").unwrap_err(),
            "--after blank: no item has that slug",
            "a done file with no status is no item"
        );
    }

    #[test]
    fn check_after_refuses_a_cycle_through_other_items() {
        let s = Scratch::new("check-after-cycle");
        let w = world(&s);
        // The what-coudl-we-cut-tidy-fairy shape: p12 -> p11, p13 -> p12, p14 -> p13, and p11 set after p14.
        item(&w, "queued", "p11", "after: p10\n");
        item(&w, "queued", "p12", "after: p11\n");
        item(&w, "running", "p13", "after: p12\n");
        item(&w, "queued", "p14", "after: p13\n");
        done(&w, "p10", "ok", "");
        assert_eq!(
            check_after(&w.dir, "", "p14", "p11").unwrap_err(),
            "--after p14: p11 would wait in a cycle (p11 -> p14 -> p13 -> p12 -> p11), so none of them would ever start"
        );
        assert!(
            check_after(&w.dir, "", "p10", "p11").is_ok(),
            "a finished item waits on nothing"
        );
        assert!(
            check_after(&w.dir, "", "p11", "p14").is_ok(),
            "the chain's own direction is no cycle"
        );
        // A diamond reaches p11 twice and is not a cycle.
        item(&w, "queued", "d1", "after: p11\n");
        item(&w, "queued", "d2", "after: p11 d1\n");
        assert!(check_after(&w.dir, "", "d2", "new").is_ok());
        // add_gates refuses it the same way.
        let e = add_gates(&w, "p11", "p14", "", "", "").unwrap_err();
        assert!(e.contains("would wait in a cycle"), "{e}");
    }

    #[test]
    fn an_add_keeps_item_slugs_and_dies_on_an_after_that_never_starts() {
        let s = Scratch::new("add-gates");
        let w = world(&s);
        item(&w, "running", "a", "");
        let g = add_gates(&w, "x", "a", "", "", "").unwrap();
        assert_eq!((g.items.as_str(), g.rows.as_str()), ("a", ""));
        assert!(g.hold.starts_with("after a"), "{}", g.hold);
        let e = add_gates(&w, "x", "zz", "", "", "").unwrap_err();
        assert_eq!(e, "--after zz: no item has that slug");
        let g = add_gates(&w, "x", "a ar-9", "", "ar-9 ar-10", "").unwrap();
        assert_eq!(
            (g.items.as_str(), g.rows.as_str()),
            ("a", "ar-9"),
            "a row just filed is open"
        );
        done(&w, "ar-9", "cancelled", "");
        let g = add_gates(&w, "x", "ar-9", "", "ar-9", "").unwrap();
        assert_eq!(
            (g.items.as_str(), g.rows.as_str()),
            ("", "ar-9"),
            "a row just filed is its gate though a cancelled item returned to it has its id"
        );
        item(&w, "running", "ar-10", "");
        let g = add_gates(&w, "x", "ar-10", "", "ar-9 ar-10", "").unwrap();
        assert_eq!(
            (g.items.as_str(), g.rows.as_str()),
            ("ar-10", ""),
            "a live item kept under the row's id is still the gate"
        );
    }

    #[test]
    fn an_add_filed_as_its_row_waits_on_each_row_and_each_outbox_line_as_given() {
        let s = Scratch::new("board-gates");
        let w = world(&s);
        let p = pending("x", "", "", "", "hold");
        assert_eq!(
            board_gates(&w, &p, false, "ar-9 outbox/blk").unwrap(),
            "after/ar-9 outbox/blk",
            "an outbox line keeps its gate until triage files it (ar-9763)"
        );
        assert_eq!(board_gates(&w, &p, false, "").unwrap(), "");
    }

    #[test]
    fn the_start_gate_and_the_waits_name_what_they_read() {
        let s = Scratch::new("start-gate");
        let w = world(&s);
        item(&w, "running", "a", "");
        let e = start_gate(Eval::new(&w), "x", "a", "", "start", "clear it first", "").unwrap_err();
        assert!(
            e.starts_with("x waits on ") && e.ends_with(", so it cannot start: clear it first"),
            "{e}"
        );
        assert!(start_gate(Eval::new(&w), "x", "", "", "start", "f", "").is_ok());
        // A review whose PR has not merged holds a start by hand, but not of that PR's own work.
        done(&w, "v", "ok", "tags: validate\nreview_pr: o/r#7\n");
        let of = |prs: &str| {
            let e = Eval::new(&w).owning(prs);
            start_gate(e, "x", "v", "", "start", "f", "")
        };
        assert!(of("").unwrap_err().contains("pr:o/r#7 not merged"));
        assert!(of("o/r#7").is_ok());
        assert_eq!(
            waits_turn("x", "normal").unwrap(),
            "agent-queue: x is normal priority, so a dispatch pass starts it in its turn"
        );
        assert!(
            waits_turn("x", "low").is_some()
                && waits_turn("x", "high").is_none()
                && waits_turn("x", "urgent").is_none()
        );
        let f = item(&w, "queued", "y", "after: a  b\n");
        assert!(waits_on(&f, "b") && waits_on(&f, "a") && !waits_on(&f, "c"));
    }

    #[test]
    fn a_gate_row_hint_is_the_command_to_run_by_hand() {
        let (h, _) = gate_row(
            "ar:ar-3",
            "",
            "agent",
            &["after/x".into(), "at/0900".into()],
        );
        assert_eq!(
            h,
            "notes ptask ar --owner agent tag --add after/x --add at/0900 ar-3 \
             && notes ptask ar --owner agent wait ar-3"
        );
        let (h, _) = gate_row("ar:ar-3", "work", "human", &["a/b".into()]);
        assert_eq!(h, "notes --profile work ptask ar  tag --add a/b ar-3");
    }

    #[test]
    fn a_row_shaped_id_is_lower_case_letters_a_dash_and_digits() {
        for (s, ok) in [
            ("ar-1", true),
            ("hc-956", true),
            ("ar1", false),
            ("Ar-1", false),
            ("ar-", false),
            ("-1", false),
            ("a-b-1", false),
        ] {
            assert_eq!(row_shaped(s), ok, "{s}");
        }
    }
}
