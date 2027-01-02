//! An ask's answer state: recording an answer, closing an ask, marking its resume spent, and the
//! delivery claim, its finish and the human's `seen`, each a check and its write in one locked
//! rewrite (set.rs), so no reader sees `status: answered` ahead of its answer and two runs never
//! claim one delivery. The bash calls these as `store` ops (cli.rs) until the verbs around them are
//! ported. Every change touches the store's markers here: `.changed`, which fleet-state.path
//! watches, and `.deliver`, which agent-ask-deliver.path watches (`.config/agent-ask/README.md`,
//! Delivery).

use super::{exit_of, EX_BAD_CALL, EX_MISSING};
use crate::store::set::{self, locked, pair, Pair};
use crate::store::text::oneline;
use agent_core::asks::{find, Ask};
use fleet_base::clock::{iso_epoch, local_iso};
use std::fs;
use std::io;
use std::path::Path;

/// A `delivering` claim this many seconds old died with its run and is taken again, unless
/// AGENT_ASK_DELIVERY_STALE says otherwise.
const DELIVERY_STALE: i64 = 600; // mechanism: past any delivery's length, so only a dead run's claim is this old

/// A delivery waiting this many seconds on a session the panel could not show ends failed, unless
/// AGENT_ASK_UNSEEN_MAX says otherwise.
const UNSEEN_MAX: i64 = 1800; // limit(fact): a delivery waits on the panel showing its session; past this the failed note shows the human

/// The queue's one change signal: a post, answer or cancel refreshes the fleet state document (and
/// the phone) within seconds, not at the next pass. The asks sit a directory down, where a watch on
/// the root sees nothing. A store it cannot touch is no error: the next pass reads the change.
pub fn queue_changed(root: &Path) {
    set::touch(root, ".changed");
}

/// An answer waits to be delivered: agent-ask-deliver.path runs `deliver --all` on it.
pub fn delivery_changed(root: &Path) {
    set::touch(root, ".deliver");
}

/// The ask in `file`, read under its lock, with the read's own error (a file that is gone is
/// `NotFound`, one it cannot read says why).
fn read(file: &Path) -> io::Result<Ask> {
    fs::read(file).map(|b| Ask::parse(&String::from_utf8_lossy(&b)))
}

/// Record `by`'s `answer` and any `extra` fields (`answer`'s delivery claim) in one locked
/// rewrite, then tell the boards. The judge and an agent answer a pending ask only, and a hold only
/// the routed ask it stands for (`answer::released`), once: false, writing nothing, when the human or a
/// cancel got there first.
pub fn record_answer(
    root: &Path,
    file: &Path,
    by: &str,
    answer: &str,
    extra: &[Pair],
    now: i64,
) -> io::Result<bool> {
    let mut pairs = vec![
        pair("status", "answered"),
        pair("answer", answer),
        pair("answered_at", &local_iso(now)),
        pair("answered_by", by),
    ];
    pairs.extend_from_slice(extra);
    let took = locked(file, false, || {
        let ask = read(file)?;
        let open = match by {
            "judge" | "agent" => ask.get("status") == "pending",
            "hold" => ask.routed() || ask.row_wait().is_some(),
            _ => true,
        };
        if open {
            set::write(file, &pairs)?;
        }
        Ok(open)
    })?;
    if took {
        queue_changed(root);
    }
    Ok(took)
}

/// What a verb that names an ask by id ends in: its message for stderr, or an exit code with one.
pub type Said = Result<String, (i32, String)>;

fn failed(id: &str, e: &io::Error) -> (i32, String) {
    (exit_of(e), format!("agent-ask: {id}: {e}"))
}

/// Close ask `id` with `status` (`drop`, the questions panel's drop, the judge's refusals), the
/// reason words joined on one line and `by` (who closed it; none written when empty);
/// `<status> <id>` to say.
pub fn close_ask(
    root: &Path,
    status: &str,
    (id, by): (&str, &str),
    reason: &[String],
    now: i64,
) -> Said {
    if id.is_empty() {
        return Err((EX_BAD_CALL, "usage: agent-ask drop <id> [reason...]".into()));
    }
    let file = find(root, id).ok_or((EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    let pairs = close_pairs(status, by, reason, now);
    set::set_fields(&file, &pairs, false).map_err(|e| failed(id, &e))?;
    queue_changed(root);
    Ok(format!("{status} {id}"))
}

/// The fields a close writes: its status and stamp, the reason on one line, and `by` when named.
fn close_pairs(status: &str, by: &str, reason: &[String], now: i64) -> Vec<Pair> {
    let mut pairs = vec![pair("status", status), pair("closed_at", &local_iso(now))];
    if !reason.is_empty() {
        pairs.push(pair("closed_reason", &oneline(&reason.join(" "))));
    }
    if !by.is_empty() {
        pairs.push(pair("closed_by", by));
    }
    pairs
}

/// Cancel ask `id` only while it is still pending, checked under its lock, so a closer that read it
/// pending earlier (the queue's moot plan ask, ar-11557) never overwrites an answer that landed since.
pub fn cancel_pending(root: &Path, (id, by): (&str, &str), reason: &[String], now: i64) -> Said {
    let pairs = close_pairs("cancelled", by, reason, now);
    let refuse =
        |status: &str| format!("agent-ask: {id} is {status}, no longer pending; left as it is");
    rewrite_if(root, id, "pending", refuse, |f| set::write(f, &pairs))?;
    Ok(format!("cancelled {id}"))
}

/// What a close wrote, which `restore` takes back out.
const CLOSE_KEYS: &[&str] = &[
    "closed_at",
    "closed_reason",
    "closed_by",
    "routed_cancelled",
    // A restored ask is the human's to reconsider: no closed row answers it behind them.
    "waits_row",
    "waits_option",
];

/// `restore <id>`: a dropped (cancelled) ask back to pending, its close stamps gone, in one locked
/// rewrite. Any other status is refused, so an answered ask is never reopened here (`reopen` is
/// the verb that re-runs an answer).
pub fn restore_ask(root: &Path, id: &str) -> Said {
    if id.is_empty() {
        return Err((EX_BAD_CALL, "usage: agent-ask restore <id>".into()));
    }
    let stamps: Vec<String> = CLOSE_KEYS.iter().map(|k| k.to_string()).collect();
    let refuse = |status: &str| {
        format!("agent-ask: {id} is {status}, not dropped; only a dropped ask is restored")
    };
    rewrite_if(root, id, "cancelled", refuse, |f| {
        set::write_dropping(f, &[pair("status", "pending")], &stamps)
    })?;
    Ok(format!("restored {id}"))
}

/// `edit <id> <text>`: a pending ask's question becomes `text`, on one line, in one locked
/// rewrite. A closed ask is refused: its question is the record of what was asked.
pub fn edit_ask(root: &Path, id: &str, text: &[String]) -> Said {
    let to = oneline(&text.join(" "));
    if id.is_empty() || to.is_empty() {
        return Err((EX_BAD_CALL, "usage: agent-ask edit <id> <text...>".into()));
    }
    let refuse = |status: &str| {
        format!("agent-ask: {id} is {status}; only a pending ask's question is edited")
    };
    let ask = find(root, id).and_then(|f| Ask::read(&f));
    if let Some(why) = ask.and_then(|a| super::consent::fixed(&a)) {
        return Err((EX_BAD_CALL, format!("agent-ask edit: {why}")));
    }
    rewrite_if(root, id, "pending", refuse, |f| {
        set::write(f, &[pair("question", &to)])
    })?;
    Ok(format!("edited {id}"))
}

/// Rewrite ask `id` with `write` under its lock only while its status is `want`, then tell the
/// queue. Another status writes nothing and is refused with `refuse(status)`.
fn rewrite_if(
    root: &Path,
    id: &str,
    want: &str,
    refuse: impl FnOnce(&str) -> String,
    write: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), (i32, String)> {
    let file = find(root, id).ok_or((EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    let took = locked(&file, false, || {
        let status = read(&file)?.get("status").to_string();
        if status != want {
            return Ok(Some(status));
        }
        write(&file)?;
        Ok(None)
    })
    .map_err(|e| failed(id, &e))?;
    if let Some(status) = took {
        return Err((EX_BAD_CALL, refuse(&status)));
    }
    queue_changed(root);
    Ok(())
}

/// Stamp `resumed_at` on ask `id`, so it leaves the `resumable` queue. A producer marks before it
/// runs the resume, never after: a resume that crashes half way would otherwise re-run on every
/// fire, and these create tickets and cut branches. An ask stamped already keeps its stamp.
pub fn mark_resumed(root: &Path, id: &str, now: i64) -> Said {
    if id.is_empty() {
        return Err((EX_BAD_CALL, "usage: agent-ask mark-resumed <id>".into()));
    }
    let file = find(root, id).ok_or((EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    locked(&file, false, || {
        if !read(&file)?.get("resumed_at").is_empty() {
            return Ok(format!("agent-ask: {id} already resumed"));
        }
        set::write(&file, &[pair("resumed_at", &local_iso(now))])?;
        Ok(format!("resumed {id}"))
    })
    .map_err(|e| failed(id, &e))
}

/// The human read ask `id`'s failed delivery note on a board: it becomes `seen` and leaves the
/// boards. Any other delivery is left as it is.
pub fn delivery_seen(root: &Path, id: &str) -> Said {
    let usage = || {
        (
            EX_BAD_CALL,
            "usage: agent-ask delivery-seen <id>".to_string(),
        )
    };
    let file = find(root, id).ok_or_else(usage)?;
    let seen = locked(&file, false, || {
        let unread = read(&file)?.get("delivery") == "failed";
        if unread {
            set::write(&file, &[pair("delivery", "seen")])?;
        }
        Ok(unread)
    })
    .map_err(|e| failed(id, &e))?;
    if seen {
        queue_changed(root);
    }
    Ok(String::new())
}

/// AGENT_ASK_DELIVERY_STALE when it is a number, else [`DELIVERY_STALE`].
pub fn delivery_stale() -> i64 {
    std::env::var("AGENT_ASK_DELIVERY_STALE")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(DELIVERY_STALE)
}

/// Claim the ask's delivery (`delivering`, stamped now) and return the stamp: a queued one, or a
/// claim at least `stale` seconds old (an unreadable stamp is that old). None, writing nothing, when
/// there is no delivery to take, so two runs never type one answer twice, or the ask is gone (a
/// cancel archived it after `deliver --all` listed it).
pub fn claim_delivery(file: &Path, now: i64, stale: i64) -> io::Result<Option<String>> {
    locked(file, false, || {
        let ask = match read(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            r => r?,
        };
        let free = match ask.get("delivery") {
            "queued" => true,
            "delivering" => now - iso_epoch(ask.get("delivery_at")).unwrap_or(0) >= stale,
            _ => false,
        };
        if !free {
            return Ok(None);
        }
        let stamp = local_iso(now);
        set::write(
            file,
            &[pair("delivery", "delivering"), pair("delivery_at", &stamp)],
        )?;
        Ok(Some(stamp))
    })
}

/// End the claim stamped `stamp` as `state` (`done` or `failed`) with `note`; `spent`: a beside
/// answer's `delivery_answer` is cleared, since it went. A wait it had (`defer_delivery`) is over. It
/// ends that claim only: an answer given meanwhile queued a new delivery, and that one stays (false).
/// The boards are told either way.
pub fn finish_delivery(
    root: &Path,
    file: &Path,
    stamp: &str,
    state: &str,
    note: &str,
    spent: bool,
    now: i64,
) -> io::Result<bool> {
    let ended = locked(file, false, || {
        let ask = match read(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            r => r?,
        };
        if ask.get("delivery") != "delivering" || ask.get("delivery_at") != stamp {
            return Ok(false);
        }
        let mut pairs = vec![
            pair("delivery", state),
            pair("delivery_at", &local_iso(now)),
            pair("delivery_note", note),
        ];
        if spent {
            pairs.push(pair("delivery_answer", ""));
        }
        if !ask.get("delivery_wait_since").is_empty() {
            pairs.extend([pair("delivery_wait", ""), pair("delivery_wait_since", "")]);
        }
        set::write(file, &pairs)?;
        Ok(true)
    });
    queue_changed(root);
    ended
}

/// AGENT_ASK_UNSEEN_MAX when it is a number, else [`UNSEEN_MAX`].
pub fn unseen_max() -> i64 {
    std::env::var("AGENT_ASK_UNSEEN_MAX")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(UNSEEN_MAX)
}

/// What [`defer_delivery`] did with a claim.
#[derive(Debug, PartialEq, Eq)]
pub enum Deferred {
    /// The claim is no longer the ask's: nothing written.
    Gone,
    /// Back in the queue for the next pass, `delivery_wait` saying why.
    Waits,
    /// It waited `max` seconds, so it ended failed with this note.
    Failed(String),
}

/// The claim stamped `stamp` acts on a session the panel could not show (`why`), so it goes back to
/// `queued` for the next pass, `delivery_wait` saying why and `delivery_wait_since` when the wait
/// began. One waiting `max` seconds ends `failed` instead, so a board shows it "not sent": a panel
/// that never reads would otherwise hold the answer with nothing saying so. The boards are told,
/// unless the wait is the same as the last pass's, which changes nothing a board shows.
pub fn defer_delivery(
    root: &Path,
    file: &Path,
    stamp: &str,
    why: &str,
    now: i64,
    max: i64,
) -> io::Result<Deferred> {
    let (done, touched) = locked(file, false, || {
        let ask = match read(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Deferred::Gone, false)),
            r => r?,
        };
        if ask.get("delivery") != "delivering" || ask.get("delivery_at") != stamp {
            return Ok((Deferred::Gone, false));
        }
        let why = oneline(why);
        let first = match ask.get("delivery_wait_since") {
            "" => local_iso(now),
            s => s.to_string(),
        };
        let at = iso_epoch(&first).unwrap_or(now);
        if now - at >= max {
            let note = format!("{why} since {first}, so the answer reached no session");
            set::write(
                file,
                &[
                    pair("delivery", "failed"),
                    pair("delivery_at", &local_iso(now)),
                    pair("delivery_note", &note),
                    pair("delivery_wait", ""),
                    pair("delivery_wait_since", ""),
                ],
            )?;
            return Ok((Deferred::Failed(note), true));
        }
        let same = ask.get("delivery_wait") == why;
        set::write(
            file,
            &[
                pair("delivery", "queued"),
                pair("delivery_at", &local_iso(now)),
                pair("delivery_wait", &why),
                pair("delivery_wait_since", &first),
            ],
        )?;
        Ok((Deferred::Waits, !same))
    })?;
    if touched {
        queue_changed(root);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};
    use std::fs;

    const NOW: i64 = 1_733_605_205;

    fn ask(s: &Scratch, body: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = s.0.join("asks");
        let f = root.join("demo/A1.md");
        write(&f, body);
        (root, f)
    }

    fn text(f: &Path) -> String {
        fs::read_to_string(f).unwrap()
    }

    fn marker(root: &Path, name: &str) -> bool {
        root.join(name).exists()
    }

    #[test]
    fn cancel_pending_closes_a_pending_ask_and_never_an_answered_one() {
        let s = fleet_base::test_util::Scratch::new("cancel-pending");
        let (root, f) = ask(&s, "id: A1\nstatus: pending\n");
        let why = ["moot".to_string()];
        assert_eq!(
            cancel_pending(&root, ("A1", "agent-queue"), &why, NOW).unwrap(),
            "cancelled A1"
        );
        let at = local_iso(NOW);
        assert_eq!(
            text(&f),
            format!("id: A1\nstatus: cancelled\nclosed_at: {at}\nclosed_reason: moot\nclosed_by: agent-queue\n")
        );
        fs::write(&f, "id: A1\nstatus: answered\nanswer: approve\n").unwrap();
        assert!(cancel_pending(&root, ("A1", "agent-queue"), &why, NOW).is_err());
        assert_eq!(text(&f), "id: A1\nstatus: answered\nanswer: approve\n");
    }

    #[test]
    fn record_answer_writes_the_answer_fields_and_the_extra_in_one_rewrite() {
        let s = Scratch::new("state-record");
        let (root, f) = ask(&s, "id: A1\nstatus: pending\nquestion: go?\n");
        let extra = [pair("delivery", "queued"), pair("delivery_at", "t0")];
        assert!(record_answer(&root, &f, "human", "go", &extra, NOW).unwrap());
        let at = local_iso(NOW);
        assert_eq!(
            text(&f),
            format!("id: A1\nstatus: answered\nquestion: go?\nanswer: go\nanswered_at: {at}\nanswered_by: human\ndelivery: queued\ndelivery_at: t0\n")
        );
        assert!(marker(&root, ".changed"));
    }

    #[test]
    fn the_judge_and_an_agent_answer_a_pending_ask_only_and_a_hold_a_routed_one() {
        let s = Scratch::new("state-record-who");
        let (root, f) = ask(&s, "id: A1\nstatus: cancelled\n");
        for by in ["judge", "agent", "hold"] {
            assert!(
                !record_answer(&root, &f, by, "x", &[], NOW).unwrap(),
                "{by}"
            );
        }
        assert_eq!(text(&f), "id: A1\nstatus: cancelled\n");
        assert!(!marker(&root, ".changed"), "nothing written, nothing told");
        fs::write(&f, "id: A1\nstatus: cancelled\nrouted_row: h1\n").unwrap();
        assert!(record_answer(&root, &f, "hold", "done", &[], NOW).unwrap());
        assert!(
            !record_answer(&root, &f, "hold", "done", &[], NOW).unwrap(),
            "once"
        );
        fs::write(&f, "id: A1\nstatus: pending\n").unwrap();
        assert!(record_answer(&root, &f, "judge", "a", &[], NOW).unwrap());
        assert!(text(&f).contains("answered_by: judge\n"));
    }

    #[test]
    fn record_answer_refuses_a_value_of_several_lines_and_fails_on_a_missing_file() {
        let s = Scratch::new("state-record-bad");
        let (root, f) = ask(&s, "id: A1\nstatus: pending\n");
        let e = record_answer(&root, &f, "human", "a\nb", &[], NOW).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(text(&f), "id: A1\nstatus: pending\n");
        let gone = root.join("demo/none.md");
        assert!(record_answer(&root, &gone, "human", "a", &[], NOW).is_err());
    }

    #[test]
    fn close_ask_writes_status_closed_at_and_the_reason_on_one_line() {
        let s = Scratch::new("state-close");
        let (root, f) = ask(&s, "id: A1\nstatus: pending\n");
        let why = ["refused at post:".to_string(), "a\tb\n  c ".to_string()];
        assert_eq!(
            close_ask(&root, "cancelled", ("A1", "human"), &why, NOW).unwrap(),
            "cancelled A1"
        );
        let at = local_iso(NOW);
        assert_eq!(
            text(&f),
            format!("id: A1\nstatus: cancelled\nclosed_at: {at}\nclosed_reason: refused at post: a b c\nclosed_by: human\n")
        );
        assert!(marker(&root, ".changed"));
        close_ask(&root, "cancelled", ("A1", ""), &[String::new()], NOW).unwrap();
        assert!(
            text(&f).contains("closed_reason: \n"),
            "an empty reason is still written"
        );
        assert_eq!(
            close_ask(&root, "cancelled", ("", ""), &[], NOW)
                .unwrap_err()
                .0,
            2
        );
        assert_eq!(
            close_ask(&root, "cancelled", ("nope", ""), &[], NOW).unwrap_err(),
            (1, "agent-ask: no ask 'nope'".into())
        );
    }

    #[test]
    fn restore_takes_a_dropped_ask_back_to_pending_and_refuses_any_other() {
        let s = Scratch::new("state-restore");
        let (root, f) = ask(&s, "id: A1\nstatus: pending\nquestion: q\n");
        close_ask(&root, "cancelled", ("A1", "human"), &["stale".into()], NOW).unwrap();
        assert_eq!(restore_ask(&root, "A1").unwrap(), "restored A1");
        assert_eq!(text(&f), "id: A1\nstatus: pending\nquestion: q\n");
        // NEGATIVE CONTROL: a pending (or answered) ask is not restored, and is left as it is.
        assert_eq!(restore_ask(&root, "A1").unwrap_err().0, 2);
        assert_eq!(text(&f), "id: A1\nstatus: pending\nquestion: q\n");
        assert_eq!(restore_ask(&root, "").unwrap_err().0, 2);
        assert_eq!(restore_ask(&root, "nope").unwrap_err().0, 1);
    }

    #[test]
    fn edit_rewrites_a_pending_question_on_one_line_only() {
        let s = Scratch::new("state-edit");
        let (root, f) = ask(&s, "id: A1\nstatus: pending\nquestion: old\n");
        let to = ["new\nwords".to_string(), "here".to_string()];
        assert_eq!(edit_ask(&root, "A1", &to).unwrap(), "edited A1");
        assert_eq!(
            text(&f),
            "id: A1\nstatus: pending\nquestion: new words here\n"
        );
        assert_eq!(edit_ask(&root, "A1", &[]).unwrap_err().0, 2);
        // NEGATIVE CONTROL: a closed ask keeps its question.
        close_ask(&root, "cancelled", ("A1", ""), &[], NOW).unwrap();
        assert_eq!(edit_ask(&root, "A1", &["x".into()]).unwrap_err().0, 2);
        assert!(text(&f).contains("question: new words here\n"));
    }

    #[test]
    fn mark_resumed_stamps_once() {
        let s = Scratch::new("state-resumed");
        let (root, f) = ask(&s, "id: A1\nstatus: answered\n");
        assert_eq!(mark_resumed(&root, "A1", NOW).unwrap(), "resumed A1");
        let once = text(&f);
        assert!(once.ends_with(&format!("resumed_at: {}\n", local_iso(NOW))));
        assert_eq!(
            mark_resumed(&root, "A1", NOW + 60).unwrap(),
            "agent-ask: A1 already resumed"
        );
        assert_eq!(text(&f), once, "not restamped");
        assert_eq!(mark_resumed(&root, "", NOW).unwrap_err().0, 2);
        assert_eq!(mark_resumed(&root, "nope", NOW).unwrap_err().0, 1);
    }

    #[test]
    fn delivery_seen_takes_a_failed_delivery_only() {
        let s = Scratch::new("state-seen");
        let (root, f) = ask(&s, "id: A1\ndelivery: done\n");
        delivery_seen(&root, "A1").unwrap();
        assert_eq!(text(&f), "id: A1\ndelivery: done\n");
        assert!(!marker(&root, ".changed"));
        fs::write(&f, "id: A1\ndelivery: failed\n").unwrap();
        delivery_seen(&root, "A1").unwrap();
        assert_eq!(text(&f), "id: A1\ndelivery: seen\n");
        assert!(marker(&root, ".changed"));
        assert_eq!(delivery_seen(&root, "").unwrap_err().0, 2);
        assert_eq!(delivery_seen(&root, "nope").unwrap_err().0, 2);
    }

    #[test]
    fn a_claim_takes_a_queued_delivery_or_a_stale_one_and_nothing_else() {
        let s = Scratch::new("state-claim");
        let (_, f) = ask(&s, "id: A1\ndelivery: queued\n");
        let stamp = claim_delivery(&f, NOW, 600).unwrap().unwrap();
        assert_eq!(stamp, local_iso(NOW));
        assert_eq!(
            text(&f),
            format!("id: A1\ndelivery: delivering\ndelivery_at: {stamp}\n")
        );
        assert_eq!(
            claim_delivery(&f, NOW + 599, 600).unwrap(),
            None,
            "a live claim"
        );
        assert_eq!(
            claim_delivery(&f, NOW + 600, 600).unwrap(),
            Some(local_iso(NOW + 600)),
            "a stale claim is taken again"
        );
        fs::write(&f, "id: A1\ndelivery: delivering\ndelivery_at: soon\n").unwrap();
        assert!(
            claim_delivery(&f, NOW, 600).unwrap().is_some(),
            "an unreadable stamp is stale"
        );
        for d in ["done", "failed", "seen", ""] {
            fs::write(&f, format!("id: A1\ndelivery: {d}\n")).unwrap();
            assert_eq!(claim_delivery(&f, NOW, 600).unwrap(), None, "{d}");
        }
        let gone = f.with_file_name("gone.md");
        assert_eq!(
            claim_delivery(&gone, NOW, 600).unwrap(),
            None,
            "an ask archived meanwhile"
        );
        assert!(!gone.exists());
    }

    #[test]
    fn a_finish_ends_its_own_claim_only_and_tells_the_boards_either_way() {
        let s = Scratch::new("state-finish");
        let (root, f) = ask(&s, "id: A1\ndelivery: queued\ndelivery_answer: beside\n");
        let stamp = claim_delivery(&f, NOW, 600).unwrap().unwrap();
        assert!(!finish_delivery(&root, &f, "other", "done", "x", false, NOW).unwrap());
        assert!(marker(&root, ".changed"));
        assert!(text(&f).contains("delivery: delivering\n"));
        assert!(finish_delivery(&root, &f, &stamp, "failed", "no session", true, NOW + 5).unwrap());
        assert_eq!(
            text(&f),
            format!(
                "id: A1\ndelivery: failed\ndelivery_answer: \ndelivery_at: {}\ndelivery_note: no session\n",
                local_iso(NOW + 5)
            )
        );
        assert!(
            !finish_delivery(&root, &f, &stamp, "done", "x", false, NOW).unwrap(),
            "ended already"
        );
    }

    #[test]
    fn a_finish_ends_a_wait_it_had() {
        let s = Scratch::new("state-finish-wait");
        let (root, f) = ask(&s, "id: A1\ndelivery: queued\n");
        let stamp = claim_delivery(&f, NOW, 600).unwrap().unwrap();
        defer_delivery(&root, &f, &stamp, "unseen", NOW, 1800).unwrap();
        let stamp = claim_delivery(&f, NOW + 60, 600).unwrap().unwrap();
        assert!(finish_delivery(&root, &f, &stamp, "done", "went", false, NOW + 61).unwrap());
        let t = text(&f);
        assert!(
            t.contains("delivery_wait: \n") && t.contains("delivery_wait_since: \n"),
            "{t}"
        );
    }

    #[test]
    fn a_defer_queues_its_own_claim_again_and_fails_past_the_cap() {
        let s = Scratch::new("state-defer");
        let (root, f) = ask(&s, "id: A1\ndelivery: queued\n");
        let stamp = claim_delivery(&f, NOW, 600).unwrap().unwrap();
        assert_eq!(
            defer_delivery(&root, &f, "other", "unseen", NOW, 1800).unwrap(),
            Deferred::Gone
        );
        assert!(!marker(&root, ".changed"), "nothing written, nothing told");
        assert_eq!(
            defer_delivery(&root, &f, &stamp, "unseen", NOW, 1800).unwrap(),
            Deferred::Waits
        );
        assert!(marker(&root, ".changed"));
        let since = local_iso(NOW);
        let t = text(&f);
        assert!(
            t.contains("delivery: queued\n") && t.contains("delivery_wait: unseen\n"),
            "{t}"
        );
        assert!(
            t.contains(&format!("delivery_wait_since: {since}\n")),
            "{t}"
        );

        // The same wait again keeps its start and tells no board.
        fs::remove_file(root.join(".changed")).unwrap();
        let stamp = claim_delivery(&f, NOW + 60, 600).unwrap().unwrap();
        assert_eq!(
            defer_delivery(&root, &f, &stamp, "unseen", NOW + 60, 1800).unwrap(),
            Deferred::Waits
        );
        assert!(!marker(&root, ".changed"));
        assert!(text(&f).contains(&format!("delivery_wait_since: {since}\n")));

        let stamp = claim_delivery(&f, NOW + 1800, 600).unwrap().unwrap();
        let want = format!("unseen since {since}, so the answer reached no session");
        assert_eq!(
            defer_delivery(&root, &f, &stamp, "unseen", NOW + 1800, 1800).unwrap(),
            Deferred::Failed(want.clone())
        );
        let t = text(&f);
        assert!(
            t.contains("delivery: failed\n") && t.contains(&format!("delivery_note: {want}\n")),
            "{t}"
        );
        assert!(
            t.contains("delivery_wait: \n") && t.contains("delivery_wait_since: \n"),
            "{t}"
        );
        assert!(marker(&root, ".changed"));
    }

    #[test]
    fn the_markers_are_touched_in_the_root() {
        let s = Scratch::new("state-markers");
        queue_changed(&s.0);
        delivery_changed(&s.0);
        assert!(marker(&s.0, ".changed") && marker(&s.0, ".deliver"));
        queue_changed(&s.0.join("missing"));
    }

    #[test]
    fn a_failed_write_says_which_ask_and_why() {
        let e = io::Error::other("disk full");
        assert_eq!(
            failed("A1", &e),
            (exit_of(&e), "agent-ask: A1: disk full".to_string())
        );
    }
}
