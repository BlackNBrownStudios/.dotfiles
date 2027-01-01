//! Intake is new wants only (the human, 2026-12-06: "I only want the clean necessary rows to come
//! in for now"). The project `## Inbox` (the human's lines) and the outbox (a session's follow-ups
//! and improvements) are its one front door.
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
//! The kind check ([`kind_refusal`]) comes first on both doors: an agent's CI, test, build, deploy
//! or marketing row is refused whatever reason it gives (the human, 2026-12-31), passing only the
//! person's want, a carried origin (a plan's phases, a story row), a plan phase's pass or verify gap
//! ([`pass_admits`]), dispatch's verify row of a landed epic and shepherd's one row for a test red
//! on several branches at once (`notes-gate-shared-red`).
//!
//! The per-project pause (`#intake/paused`, set on the Projects tab or by `notes projects
//! --intake`) is a separate check ([`pause_refusal`]): a paused board takes no new agent row, gated
//! or not, from any writer of new work. It passes, each by its `notes-pause-*` row: the person's own
//! words (`--want` on a human channel, a person at a terminal), a fault happening now (a `#why/` at
//! level urgent, [`urgent_in`]; one at high still waits), a split of a row already on the board
//! (`ptask split`), a plan's phases and a story row (`Writer::held_by_pause`). There is no daily quota (the
//! human, 2026-12-08: "remove all caps on inbox ingesting") and no fleet-wide hold (2026-12-07:
//! "there should be no intake hold"); stopping intake everywhere is the inbox runners' `ENABLED`.

use crate::admission::{self, Table};
use crate::config::Profile;
use crate::ingest::{self, Event};
use crate::reasons::{self, Reason};
use anyhow::Result;

/// What `ptask add` and `ptask file` exit with when the gate or the pause refuses a row: nothing was
/// written, and the reason is on stderr. `notes inbox-triage` keeps a gate refusal as an
/// improvement and leaves a paused board's line in its inbox until the board reopens.
pub const EXIT_GATED: i32 = 6;

/// The reason levels that admit a row: the evidenced ones.
const ADMITS: [&str; 2] = ["urgent", "high"];

/// The reason a wanted row carries, which a session may not give itself.
const ASKED: &str = "requested";

/// The urgent reason a verify pass gives a row already on the board with `ptask tag --why` (a fault
/// pulled forward because it blocks landing or dispatch, answers a live red, or is a small fix;
/// ar-6307). It is no red or outage: a new row carrying it is refused, and it passes no pause.
const RANKED: &str = "quick-fault";

/// The words every gate refusal carries. The shell tells a gate refusal from a pause (both
/// exit 6) by them: inbox-triage `route.sh` `file_routed`, `agentctl-docs-cleanup`
/// and `notes inbox-plan`. Change them only with those readers.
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

/// The person's want a waiting line carries: its `#want/<channel>` tag, which only
/// `project_tasks::inbox_followup` writes from a writer's `--want` (a caller's typed tag is
/// refused, `project_tasks::refuse_carried_want`), when the channel is a human one and
/// `notes-gate-want` is on. Triage files such a line with it, so a want an automated writer passed
/// (`agent-queue add --want human`) is never gated or kept as an improvement (ar-12979).
pub(crate) fn carried_want(text: &str) -> Option<&'static str> {
    let t = admission::table();
    crate::md::find_hashtags(text)
        .iter()
        .filter_map(|tag| tag.strip_prefix("want/"))
        .find_map(|w| crate::projects::want_channel(w).ok())
        .filter(|w| asked(t, admission::GATE_WANT, Some(w)))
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
    let admitting = admitting(t, all);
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

/// The work an agent may not start on its own, whatever reason it gives (the human, 2026-12-31: "ci
/// work should be blocked from getting in on the agent system"): each kind, the words that name it
/// as a row's type, scope or bare topic tag only (`test:`, `fix(ci):`, `#deploy`, where the bare word
/// is too common: "the api key is printed in the deploy output" is a security fault, "the e2e probe
/// shows 502" an outage), and the words or phrases that name it anywhere (`flaky`, `demo build`).
struct Kind {
    name: &'static str,
    heads: &'static [&'static str],
    words: &'static [&'static str],
}

const KINDS: [Kind; 5] = [
    Kind {
        name: "CI",
        heads: &["ci", "cd", "workflow", "workflows", "actions"],
        words: &[
            "flaky",
            "flake",
            "flakes",
            "flakiness",
            "quarantine",
            "quarantined",
            "github actions",
            "merge queue",
            "ci job",
            "ci run",
            "ci time",
        ],
    },
    Kind {
        name: "test",
        heads: &["test", "tests", "testing", "bats", "e2e", "coverage"],
        words: &[
            "untested",
            "coverage",
            "regression test",
            "missing test",
            "no test",
            "add a test",
            "playtest suite",
        ],
    },
    Kind {
        name: "build",
        heads: &["build", "builds", "compile", "artifact", "artifacts"],
        words: &[
            "demo build",
            "nightly build",
            "release build",
            "steam build",
            "build time",
            "build cache",
            "build fails",
            "build failure",
            "compile time",
        ],
    },
    Kind {
        name: "deploy",
        heads: &["deploy", "deploys", "deployment", "release", "rollout"],
        words: &[
            "redeploy",
            "deploy step",
            "deploy drift",
            "deploy fails",
            "deploy failure",
        ],
    },
    Kind {
        name: "marketing",
        heads: &["mkt", "press", "social"],
        words: &[
            "marketing",
            "trailer",
            "newsletter",
            "press kit",
            "next fest",
            "store page",
            "social post",
            "launch post",
        ],
    },
];

/// The board whose every row is marketing work.
const MARKETING: &str = "marketing";

/// The words shepherd's one row for a test red on several branches at once carries
/// (fleet `shepherd/shared.rs` `file`: `fix(test): <test> red on several branches at once`). Change
/// them only with that writer.
const SHARED_RED: &str = "red on several branches at once";

/// The kind of work an agent may not start on its own that `row` is ([`KINDS`]), or None. `project`
/// is its board when known: every row of the marketing board is marketing work. A tag with a value
/// is no word, so a `#why/` reason, a `#size/` or a `#p:` names nothing; a bare topic tag (`#ci`) is
/// the row's own word, as `notes improve` reads it.
pub(crate) fn human_only(project: Option<&str>, row: &str) -> Option<&'static str> {
    if project == Some(MARKETING) {
        return Some("marketing");
    }
    let text = row
        .trim_start()
        .trim_start_matches("- [ ]")
        .to_ascii_lowercase();
    let own: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !(w.starts_with('#') && w.contains(['/', ':'])))
        .collect();
    // The `type(scope):` head, its scope split on `,` and `/` (`fix(ci,build):`), and each bare
    // topic tag (`#ci`): the words that say what the row is about.
    let heads: Vec<&str> = own
        .iter()
        .find(|w| !w.starts_with('#'))
        .filter(|w| w.ends_with(':'))
        .map(|w| {
            w.trim_end_matches(':')
                .trim_end_matches('!')
                .split(['(', ')', ',', '/'])
                .filter(|h| !h.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
        .chain(own.iter().filter_map(|w| w.strip_prefix('#')))
        .collect();
    let words: Vec<&str> = own
        .iter()
        .flat_map(|w| w.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    let has = |phrase: &str| {
        let p: Vec<&str> = phrase.split(' ').collect();
        words.windows(p.len()).any(|w| w == p.as_slice())
    };
    KINDS
        .iter()
        .find(|k| {
            k.heads.iter().any(|h| heads.contains(h))
                || k.words.iter().any(|w| heads.contains(w) || has(w))
        })
        .map(|k| k.name)
}

/// Whether `row` is shepherd's one row for a test red on several branches at once ([`SHARED_RED`]):
/// a `fix(test):` row naming that. Only its writer may claim it (`Writer::files_shared_red`, a line
/// from shepherd alone on the triage door, [`shared_red_line`]).
pub(crate) fn shared_red(row: &str) -> bool {
    let text = row
        .trim_start()
        .trim_start_matches("- [ ]")
        .trim_start()
        .to_ascii_lowercase();
    text.starts_with("fix(test): ") && text.contains(SHARED_RED)
}

/// Whether `row`, filed by inbox-triage from outbox `line`, is shepherd's shared-red row: every
/// `#from/` of the line is `filer` (a joined twin from any other writer claims nothing), and the
/// `notes-gate-shared-red` row is on.
pub(crate) fn shared_red_line(line: &str, row: &str, filer: &str) -> bool {
    let froms: Vec<String> = crate::md::find_hashtags(line)
        .into_iter()
        .filter_map(|t| t.strip_prefix("from/").map(str::to_lowercase))
        .collect();
    !froms.is_empty()
        && froms.iter().all(|f| f == filer)
        && admission::exempt(admission::GATE_SHARED_RED)
        && shared_red(row)
}

/// Why an agent's `row` may not enter `project`'s board because it is CI, test, build, deploy or
/// marketing work ([`human_only`]), or None. It comes before the evidence gate on both doors, and
/// nothing that gate admits by (a critical reason, an epic, health work) lifts it: only the person's
/// `--want` on a human channel, here, and what a door lifts (a carried origin, a plan phase's pass
/// or a verify gap under its epic by [`pass_admits`], dispatch's verify row of a landed epic,
/// shepherd's shared-red row): the plans the person approved. It carries
/// [`GATE_MARK`], so inbox-triage keeps the line as an improvement like any gate refusal.
pub(crate) fn kind_refusal(project: &str, row: &str, want: Option<&str>) -> Option<String> {
    if !crate::config::gated_in(&crate::config::intake_gated(), project) {
        return None;
    }
    kind_refusal_in(admission::table(), project, row, want)
}

fn kind_refusal_in(t: &Table, project: &str, row: &str, want: Option<&str>) -> Option<String> {
    // A merged PR's after-deploy step and the landing of a named PR are owed work, no new idea.
    if asked(t, admission::GATE_WANT, want) || crate::improve::owed(row) {
        return None;
    }
    human_only(Some(project), row).map(|kind| {
        format!(
            "{project} {GATE_MARK} at urgent or high, and never as {kind} work: CI, test, build, deploy and marketing work reaches a board only as the person's ask, whatever reason a session gives (the human, 2026-12-31; the one exception is shepherd's row for a test red on 3 or more branches at once): pass the person's ask with --want human, or keep it with `notes improve {project} -- \"<text>\"`, so nothing was added"
        )
    })
}

/// The reasons whose `#why/` tag admits a row, while `notes-gate-why` is on: only critical work, a
/// reason at urgent or high. The human, 2026-12-08: everything below goes to improvements,
/// source-of-truth work too (it was admitted at any level, delightful-leaf P4).
fn admitting<'a>(t: &Table, all: &'a [Reason]) -> Vec<&'a str> {
    let evidence =
        |r: &&Reason| ADMITS.contains(&r.priority.as_str()) && r.slug != ASKED && r.slug != RANKED;
    all.iter()
        .filter(|r| t.on(admission::GATE_WHY) && evidence(r))
        .map(|r| r.slug.as_str())
        .collect()
}

/// Whether `row`'s own `#why/` reason admits it: what `notes improve` refuses, so a line the gate
/// admits by its reason is filed, never shelved (ar-9020: lines tagged `#why/runtime-fault` sat in
/// agent-runtime's improvements.md).
/// The list is read only for a row with a reason, so an untagged line never needs it.
pub(crate) fn evidenced(row: &str) -> Result<bool> {
    let Some(s) = reasons::slug_of(row) else {
        return Ok(false);
    };
    Ok(admitting(admission::table(), &reasons::load()?).contains(&s.as_str()))
}

/// The reasons a plan phase's split is admitted at below high: its pass is the phase's own epic
/// work, never a feature or polish the session thought of on the way (ar-5824 review). A normal
/// fault it finds is a phase of its plan (`agent-queue add --plan --phase`, planning.md "Found
/// work") or an improvement, so `fault` is not one (ar-10721: 11 such rows reached the board).
const SPLIT: [&str; 1] = ["epic-turn"];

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
/// `#origin/plan`), or it is the queue item that works such a row. A follow-up from any other item
/// is not. The tie is the record's, not the phase row's state: the phase's session often lands
/// before the sweep files its split.
fn plan_phase(p: &Profile, from: &str) -> bool {
    let mark = format!("\"origin\":\"{}\"", crate::project_tasks::ORIGIN_PLAN);
    let item = format!("\"item\":\"{from}\"");
    phase_of(
        &ingest::matching(p, |l| l.contains(&mark) || l.contains(&item)),
        from,
    )
}

/// [`rows_of`] the record of `p`.
pub(crate) fn rows_worked(p: &Profile, from: &str) -> Vec<String> {
    let item = format!("\"item\":\"{from}\"");
    let events = ingest::matching(p, |l| l.contains(&item));
    rows_of(&events, from).into_iter().map(Into::into).collect()
}

/// The rows a `#from/` names: `from` itself, and each row an `item-added` or `item-set` event ties to
/// it as its item. A third of the items get their row only by a later `item-set` (razer's record of
/// 2026-12-29); a `started` or `done` event also carries the ids of follow-ups, so neither counts.
pub(crate) fn rows_of<'a>(events: &'a [Event], from: &'a str) -> Vec<&'a str> {
    let is = |i: Option<&str>| i.is_some_and(|i| i.eq_ignore_ascii_case(from));
    events
        .iter()
        .filter(|e| matches!(e.action.as_str(), "item-added" | "item-set") && is(e.item.as_deref()))
        .filter_map(|e| e.id.as_deref())
        .chain([from])
        .collect()
}

/// Whether `events` hold the `added` or `filed` event with origin `plan` of row `from`, or of a row
/// the record ties to `from` as its item ([`rows_of`]). An `add --plan` item's slug is
/// `<plan>-p<N>`, never its row's id, and a session's `#from/` is that slug: read as a row id alone,
/// no phase item's follow-up was ever a plan phase's, and its timed remainder was dropped (ar-11894).
fn phase_of(events: &[Event], from: &str) -> bool {
    let rows = rows_of(events, from);
    events.iter().any(|e| {
        (e.action == "added" || e.action == "filed")
            && e.origin.as_deref() == Some(crate::project_tasks::ORIGIN_PLAN)
            && e.id
                .as_deref()
                .is_some_and(|i| rows.iter().any(|r| r.eq_ignore_ascii_case(i)))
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
/// landed epic. The gate admits it from that runner alone (`Writer::verifies_epic`), and a paused
/// board still holds it. Refused at the gate, no agent-runtime epic got a verify after 2026-12-02
/// and landed_unverified only grew (ar-7586).
pub(crate) fn verify_check(row: &str) -> bool {
    checked_epic(row).is_some_and(|epic| under_epic(row, &epic))
}

/// Whether `row` carries `#of/<epic>`.
fn under_epic(row: &str, epic: &str) -> bool {
    crate::md::find_hashtags(row)
        .iter()
        .any(|t| t.strip_prefix("of/") == Some(epic))
}

/// What a paused board still takes, the way back, and where a refused row goes: a row the human
/// asked for in this session files with `--want human` (any human channel passes, `asked`); a fault,
/// security or broken-behaviour row is board work `notes improve` refuses, filed again once the board
/// reopens; only a session's own nice-to-have waits in its improve list.
fn paused_why(project: &str) -> String {
    format!(
        "{project} is paused for intake (#intake/paused on its project page; reopen it with `notes projects --intake {project} --set open` or on the Projects tab): it takes only the person's own words, a fault happening now (a #why/ at urgent) and work already under way (a live queue item's follow-up, a `ptask split`, a plan phase): a row the human asked for in this session files with `--want human`; a fault, security or broken-behaviour row is board work, which `notes improve` refuses (exit 3), so file it again once the board reopens; keep only a nice-to-have of your own with `notes improve {project} -- \"<text>\"`. Nothing was added"
    )
}

/// Why `row` may not enter `project`'s board because the board is paused for intake
/// (`#intake/paused`, `notes projects --intake`), or None when it is open or the row passes the
/// pause: the person's `--want` on a human channel (`notes-pause-want`) or a fault happening now
/// (`notes-pause-urgent`, [`urgent_in`]).
pub(crate) fn pause_refusal(
    p: &Profile,
    project: &str,
    row: &str,
    want: Option<&str>,
) -> Option<String> {
    if asked(admission::table(), admission::PAUSE_WANT, want)
        || !crate::projects::intake_paused(p, project)
    {
        return None;
    }
    // An unreadable reason list passes nothing, so it tightens intake, never loosens it.
    let urgent = admission::exempt(admission::PAUSE_URGENT)
        && reasons::load().is_ok_and(|all| urgent_in(&all, row));
    (!urgent).then(|| paused_why(project))
}

/// Whether `row`'s `#why/` is a reason at level urgent in `all`: a fault happening now (an outage,
/// a live exposure). The quick-fault a verify pass ranks a row with is no red or outage, and the
/// person's `requested` is theirs to give, so neither passes.
fn urgent_in(all: &[Reason], row: &str) -> bool {
    reasons::slug_of(row).is_some_and(|s| {
        s != ASKED && s != RANKED && all.iter().any(|r| r.slug == s && r.priority == "urgent")
    })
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
        let t = admission::fixture();
        for row in [
            "- [ ] chore(ui): a nicer empty state #normal",
            "- [ ] feat(ui): a lobby filter #normal #why/feature",
        ] {
            let why = refusal_in(&t, &list(), "scratch", row, None).expect(row);
            assert!(why.contains(GATE_MARK), "{why}");
        }
    }

    #[test]
    fn each_kind_is_named_by_its_head_or_its_words_and_other_work_by_neither() {
        for (row, kind) in [
            ("- [ ] ci(lint): split the job #high", "CI"),
            ("fix(workflows): the cron runs twice", "CI"),
            ("fix(ui): the menu test is flaky", "CI"),
            ("chore: quarantine the parser job", "CI"),
            ("fix(ui): the merge queue drops a PR", "CI"),
            ("test(parser): quoted heredoc lines", "test"),
            ("fix(ui): no coverage for the pause menu", "test"),
            ("e2e(menu): the resume path", "test"),
            ("fix(build): the linker runs out of memory", "build"),
            ("perf(ui): cut the build time of the menu", "build"),
            ("fix(api): the nightly build fails", "build"),
            ("fix(deploy): the probe times out", "deploy"),
            ("chore(release): sign the notes", "deploy"),
            ("fix(api): the redeploy drops a pod", "deploy"),
            ("feat(mkt): a store page banner", "marketing"),
            ("feat(ui): a trailer for the lobby", "marketing"),
            ("chore: draft the newsletter", "marketing"),
            ("fix(ui): menu colours #ci", "CI"),
            ("#agent #from/ab12 fix(ci): the lint job", "CI"),
        ] {
            assert_eq!(human_only(None, row), Some(kind), "{row}");
        }
        assert_eq!(
            human_only(Some("marketing"), "fix(ui): the menu"),
            Some("marketing")
        );
        for row in [
            "fix(ui): the build menu drops a click",
            "fix(security): the api key is printed in the deploy output",
            "feat(ui): a launch screen",
            "fix(notes): the intake gate refuses a fault",
            "fix(api): the export times out #size/s #why/runtime-fault",
            "feat(ui): the latest score",
            "fix(hub): board is down, e2e probe shows 502 #urgent #why/outage",
            "fix(security): key leaks into test fixtures",
            "fix(api): export times out, found while landing, CI green",
        ] {
            assert_eq!(human_only(None, row), None, "{row}");
        }
    }

    #[test]
    fn a_kind_row_is_refused_whatever_its_reason_and_passes_as_the_persons_ask() {
        let t = admission::fixture();
        for row in [
            "- [ ] fix(ci): the lint job is red on main #urgent #why/runtime-fault",
            "- [ ] test(parser): a regression test #high #why/security",
        ] {
            let why = kind_refusal_in(&t, "scratch", row, None).expect(row);
            assert!(
                why.contains(GATE_MARK) && why.contains("notes improve scratch"),
                "{why}"
            );
            assert_eq!(
                kind_refusal_in(&t, "scratch", row, Some("human")),
                None,
                "{row}"
            );
        }
        assert_eq!(
            kind_refusal_in(
                &t,
                "scratch",
                "- [ ] fix(ui): the menu logs twice #high",
                None
            ),
            None
        );
        // Owed work of a PR passes: its after-deploy step and its landing.
        for owed in [
            "- [ ] check(deploy): notes doctor (left by o/r#42 merge abc1234) #high",
            "chore(ci): land o/r#42 #high",
        ] {
            assert_eq!(kind_refusal_in(&t, "scratch", owed, None), None, "{owed}");
        }
        // With the want row gone from the table, no --want lifts it.
        let bare = Table::default();
        assert!(kind_refusal_in(&bare, "scratch", "fix(ci): x", Some("human")).is_some());
    }

    #[test]
    fn shepherds_row_is_a_fix_test_row_naming_a_red_on_several_branches() {
        assert!(shared_red(
            "- [ ] fix(test): a.b red on several branches at once #high #size/s"
        ));
        assert!(!shared_red("fix(ci): a.b red on several branches at once"));
        assert!(!shared_red("fix(test): a.b red on main"));
    }

    #[test]
    fn source_of_truth_work_below_high_is_an_improvement() {
        let t = admission::fixture();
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

    /// ar-8365: a `chore(plan): finish` row with no reason and no human want is refused. Its `chore`
    /// type keeps it out of health work, so the first assert fails if that list starts to admit it.
    #[test]
    fn a_finish_plan_row_with_no_reason_and_no_want_is_refused() {
        let t = admission::fixture();
        let finish = "- [ ] chore(plan): finish 1-pr-4936-is-nifty-hippo: 1 phase left, next: \
            replace the agent-hold outbox row with the two real gaps (no push on set, no re-check \
            mid-sweep) #size/s #low";
        let r = |row: &str, want: Option<&str>| refusal_in(&t, &list(), "agent-runtime", row, want);
        assert!(
            crate::improve::health_of(finish).is_none(),
            "health work passes the gate"
        );
        let why = r(finish, None).expect("a finish row with no reason is admitted");
        assert!(
            why.contains(GATE_MARK) && why.contains("it names no reason"),
            "{why}"
        );
        // the fleet's own channels are no ask, and a reason below high is no evidence
        for (row, want) in [
            (finish.to_string(), Some("outbox")),
            (finish.to_string(), Some("ask")),
            (format!("{finish} #why/upkeep"), None),
        ] {
            assert!(r(&row, want).is_some(), "admitted: {row} {want:?}");
        }
        // NEGATIVE CONTROLS: the same row passes with the person's want or a critical reason
        assert_eq!(r(finish, Some("human")), None, "the person's want");
        let evidenced = format!("{finish} #why/runtime-fault #high");
        assert_eq!(r(&evidenced, None), None, "an evidenced fault");
    }

    #[test]
    fn an_evidenced_fault_a_requested_row_and_an_epic_pass_and_polish_is_refused() {
        let t = admission::fixture();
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
        assert!(refusal_in(&admission::fixture(), &list(), "agent-runtime", row, None).is_some());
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
        // A pass of the phase is its epic work; a normal fault, polish or a feature from it is not.
        assert!(split_reason(
            "feat(x): the next step #normal #why/epic-turn"
        ));
        for row in [
            "fix(views): focus pass over the 43 views rows #normal #why/fault",
            "chore(ui): a nicer empty state #low #why/upkeep",
            "feat(ui): a new view #normal #why/feature",
            "fix(ui): no reason #normal",
        ] {
            assert!(!split_reason(row), "{row}");
        }
    }

    /// The record of an `add --plan` row and the item that works it (ar-11894), and a row no plan filed.
    fn item_record() -> Vec<Event> {
        let ev = |action: &str, id: &str, item: Option<&str>, origin: Option<&str>| {
            let mut e = Event::new(
                action,
                "home-config",
                "",
                "feat(home-config): name the senders (P1)",
            );
            e.id = Some(id.into());
            e.item = item.map(str::to_string);
            e.origin = origin.map(str::to_string);
            e
        };
        vec![
            // The plan add's row, recorded with the adder's own item.
            ev("added", "hc-2406", Some("ask-resume-z3avqi"), Some("plan")),
            ev(
                "item-added",
                "hc-2406",
                Some("pi5-master-cut-ci-api-load-p1"),
                None,
            ),
            ev("added", "hc-9", Some("x"), None),
            ev("item-added", "hc-9", Some("some-item"), None),
            // An item linked to its row after it was queued, and one whose start names the plan's row.
            ev("item-set", "hc-2406", Some("linked-later"), None),
            ev("started", "hc-2406", Some("started-only"), None),
        ]
    }

    /// ar-11894: an `add --plan` item's slug is not its row's id, and its session's follow-up names
    /// the slug in `#from/`: the record's `item-added` ties the two, so the phase's remainder (P1b,
    /// sent to the outbox to run later) is a plan phase's pass.
    #[test]
    fn a_follow_up_from_the_item_that_works_a_plan_filed_row_is_a_plan_phase() {
        let events = item_record();
        assert!(phase_of(&events, "pi5-master-cut-ci-api-load-p1"));
        assert!(phase_of(&events, "hc-2406"), "the row id still ties");
        assert!(phase_of(&events, "linked-later"), "so does a later link");
        assert!(!phase_of(&events, "started-only"), "a start links nothing");
        // NEGATIVE CONTROLS: the item of a row no plan filed, the adder's own item, an unknown slug.
        for from in [
            "some-item",
            "ask-resume-z3avqi",
            "pi5-master-cut-ci-api-load-p2",
        ] {
            assert!(!phase_of(&events, from), "{from}");
        }
    }

    #[test]
    fn a_timed_p1b_line_from_the_phase_item_passes_the_gate_through_the_record() {
        let events = item_record();
        let root = std::env::temp_dir().join(format!("gate-p1b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = crate::config::test_profile(&root.to_string_lossy());
        std::fs::create_dir_all(&p.state_dir).unwrap();
        let record: String = events
            .iter()
            .map(|e| format!("{}\n", serde_json::to_string(e).unwrap()))
            .collect();
        std::fs::write(ingest::path(&p), record).unwrap();
        let t = admission::fixture();
        let p1b = "- [ ] check(k3s): P1b read one CI peak's senders #normal #why/epic-turn #at/2026-12-29/1130";
        let from = Some("pi5-master-cut-ci-api-load-p1");
        assert!(refusal_in(&t, &list(), "home-config", p1b, None).is_some());
        assert!(
            pass_admits(&p, from, p1b),
            "the phase's own remainder is filed"
        );
        // NEGATIVE CONTROLS: the same line from an item no plan filed, and a fault from the phase.
        assert!(!pass_admits(&p, Some("some-item"), p1b));
        assert!(!pass_admits(
            &p,
            from,
            "- [ ] fix(k3s): a flake #normal #why/fault"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// ar-10721: a plan phase's normal-priority fault follow-up is refused, as `intake_refusal`
    /// judges it (the gate's refusal, lifted only by `pass_admits`); its epic pass and an evidenced
    /// fault from the same phase still reach the board.
    #[test]
    fn a_plan_phase_fault_follow_up_is_refused_and_its_epic_pass_and_a_runtime_fault_pass() {
        let root = std::env::temp_dir().join(format!("gate-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = crate::config::test_profile(&root.to_string_lossy());
        std::fs::create_dir_all(&p.state_dir).unwrap();
        let mut phase = Event::new("added", "agent-runtime", "", "feat(x): P2 the phase");
        phase.id = Some("ar-5604".into());
        phase.origin = Some(crate::project_tasks::ORIGIN_PLAN.into());
        std::fs::write(
            ingest::path(&p),
            format!("{}\n", serde_json::to_string(&phase).unwrap()),
        )
        .unwrap();
        let t = admission::fixture();
        let refused = |row: &str| {
            refusal_in(&t, &list(), "agent-runtime", row, None)
                .filter(|_| !pass_admits(&p, Some("ar-5604"), row))
        };
        let fault = "- [ ] fix(hub): the clock test flakes #normal #why/fault";
        let why = refused(fault).expect("a plan phase's normal fault is admitted");
        assert!(why.contains(GATE_MARK), "{why}");
        // NEGATIVE CONTROLS: the phase's epic pass and an evidenced fault pass, and the epic pass
        // passes only by its plan phase, not from an item no plan filed.
        let epic_turn = "- [ ] feat(x): the next step #normal #why/epic-turn";
        assert_eq!(refused(epic_turn), None);
        assert!(!pass_admits(&p, Some("ar-9"), epic_turn));
        assert_eq!(
            refused("- [ ] fix(hub): the clock stops every night #high #why/runtime-fault"),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_machine_want_is_gated_and_paused_and_a_human_channel_passes() {
        let t = admission::fixture();
        let polish = "- [ ] chore(views): tidy the chip colours #low #why/upkeep";
        let r = |want: Option<&str>| refusal_in(&t, &list(), "agent-runtime", polish, want);
        assert!(r(None).is_some());
        for machine in ["ask", "outbox"] {
            assert!(
                r(Some(machine)).is_some(),
                "--want {machine} is no ask of the person"
            );
            assert!(!asked(&t, admission::PAUSE_WANT, Some(machine)));
        }
        for human in ["human", "phone"] {
            assert_eq!(r(Some(human)), None, "--want {human}");
            assert!(asked(&t, admission::PAUSE_WANT, Some(human)));
        }
    }

    #[test]
    fn a_row_that_is_off_removes_its_skip_and_the_rest_stay() {
        let on = admission::fixture();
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
    }

    #[test]
    fn a_paused_board_names_what_it_still_takes_and_the_way_back() {
        let w = paused_why("agent-runtime");
        assert!(w.contains("--intake agent-runtime --set open"), "{w}");
        assert!(w.contains("notes improve agent-runtime"), "{w}");
        assert!(w.contains("broken-behaviour row is board work"), "{w}");
        assert!(!w.contains("intake.daily_cap"), "{w}");
    }

    #[test]
    fn only_a_fault_happening_now_passes_the_pause_and_a_high_reason_still_waits() {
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
