//! close_sample: the timer closer. Every row it reads already has a close verdict of now
//! (sessions/close.rs: quiet FLEET_IDLE_CLOSE_MIN, or a DONE row whose item is back in the queue,
//! nothing that would lose work), so it re-proves none of it but the quiet, which still_quiet reads
//! again right before it acts.
//! - Empty prompt, nothing typed yet: claim (mark_close, once per session) and type
//!   `/wind-down auto`, `/wind-down quiet` for CHAT. Typing is the one model-free way in; a
//!   SendMessage to another permission mode waits unseen. A pane another send holds (exit 75) gives
//!   its claim back.
//! - Prompt not typeable (a draft, a dialog, copy mode), nothing typed yet: close its window.
//! - Typed FLEET_IDLE_CLOSE_MIN ago and still due (WINDOW, close_refused): whatever it did with the
//!   close (a red stopped it), it is quiet again with nothing to land: close it.
//!
//! A window closes only unshown, with Claude in front (an editor's buffer is not in the scrollback)
//! and no turn running in its footer, by wind-down close (scrollback, window, a reap that refuses
//! a dirty tree), its own open asks set to reopen it first (logged once in .reopen-failed when one
//! cannot be). A failed close is recorded in .close-failed (not tried again) and paged once
//! (close_page). A worker's pane goes over ssh (pane_run). Having acted, it refreshes the document
//! so cmd_due reads it.

use super::ledger::note;
use super::rows::{self, clean, Doc};
use super::screen::{idle_prompt, working_footer};
use super::sys::{self, now};
use super::Ctx;
use crate::kept::Call;
use fleet_base::json::Value;
use std::path::Path;

/// The closes the shepherd types, each a mode the wind-down skill names (typed_prefixes.bats).
const CLOSE_AUTO: &str = "/wind-down auto";
const CLOSE_QUIET: &str = "/wind-down quiet";
use fleet_base::call::EX_TEMPFAIL;

fn has_line(p: &Path, line: &str) -> bool {
    sys::slurp(p).lines().any(|l| l == line)
}

/// The rows whose plan is done with items still running: `[sid, target, item]`.
fn item_rows(doc: &Doc, idle_close_min: i64) -> Vec<[String; 3]> {
    let mut out = Vec::new();
    for r in doc.sessions() {
        let items = r.at("close").at("items").items();
        let n = |k: &str| r.at(k).as_f64().unwrap_or(0.0);
        let idle = if rows::s(r.at("bucket")) == "PARKED" {
            n("idle_min")
        } else {
            n("idle_min").min(n("age_min"))
        };
        if !matches!(r.at("host"), Value::Null)
            || items.is_empty()
            || !matches!(r.at("wake"), Value::Null)
            || idle < idle_close_min as f64
        {
            continue;
        }
        let (Some(sid), Some(target)) = (clean(r.at("session_id")), clean(r.at("target"))) else {
            continue;
        };
        for it in items {
            out.push([
                sid.to_string(),
                target.to_string(),
                rows::tsv(&rows::tostring(it)),
            ]);
        }
    }
    out
}

/// `agent-queue move <slug> ...`, its start left to the queue.
fn item_move(slug: &str, argv: &[&str]) -> Call {
    let args = [&["move", slug], argv].concat();
    crate::queue::TOOL.call(&args).env("AGENT_QUEUE_START", "0")
}

/// Why a done move refused (exit 6 or 7) leaves the item to another closer.
fn park_why(out: &sys::Out) -> &'static str {
    if out.rc == 7 {
        "its PR waits on its validate item's verdict, whose landing closes it"
    } else if out.out.contains("whose cause") {
        "its cause is still red; reap closes it once triage no longer lists it"
    } else {
        "its watch still trips; reap closes it once the watch reads OK"
    }
}

/// The name of a failed item close's mark, None when it would leave the marks' directory or either
/// half is empty.
fn item_key(sid: &str, slug: &str) -> Option<String> {
    let key = format!("{sid}.{slug}");
    let bad = key.contains('/') || key.contains("..") || key.starts_with('.') || key.ends_with('.');
    (!bad).then_some(key)
}

/// Close the queue item of a row whose plan has nothing left to land. A refused or failed move
/// waits FLEET_IDLE_CLOSE_MIN before the next try: a lock held for a moment is retried, and a
/// refusal is logged once an hour, not at every check.
fn close_items_sample(ctx: &Ctx, doc: &Doc) {
    let failed = ctx.ledger.join(".item-close-failed");
    let _ = std::fs::create_dir_all(&failed);
    let mut acted = false;
    for [sid, target, slug] in item_rows(doc, ctx.idle_close_min) {
        let Some(key) = item_key(&sid, &slug) else {
            continue;
        };
        let marker = failed.join(&key);
        if sys::age_secs(&marker).is_some_and(|a| sys::within(a, ctx.idle_close_min)) {
            continue;
        }
        acted |= close_item(ctx, &target, &slug, &marker);
    }
    if acted {
        sys::state_refresh(ctx, now() + 1);
    }
}

/// Move one item to done, else park it in review when its PR or its cause holds it. True when it
/// moved; a failure leaves the marker.
fn close_item(ctx: &Ctx, target: &str, slug: &str, marker: &Path) -> bool {
    let out = sys::tool_both(item_move(
        slug,
        &[
            "done",
            "--status",
            "ok",
            "--if",
            "running",
            "--why",
            "shepherd close: every phase of its plan is done or queued, nothing left to land",
        ],
    ));
    match out.rc {
        0 => {
            note(
                ctx,
                &format!("close: {target}: closed its item {slug}, every phase is done or queued"),
            );
            true
        }
        // The item left running meanwhile: nothing to close.
        3 => false,
        6 | 7 => park_item(ctx, target, slug, marker, park_why(&out)),
        _ => {
            // lossy: a backoff mark; one not written only retries the close a pass early
            let _ = std::fs::write(marker, "");
            let last: String = out
                .out
                .trim_end_matches('\n')
                .lines()
                .last()
                .unwrap_or("")
                .chars()
                .take(200)
                .collect();
            note(ctx, &format!("close: {target}: could not close its item {slug} ({last}); the nudge carries it"));
            false
        }
    }
}

fn park_item(ctx: &Ctx, target: &str, slug: &str, marker: &Path, why: &str) -> bool {
    match item_move(slug, &["review", "--if", "running"]).run().rc {
        0 => {
            note(
                ctx,
                &format!("close: {target}: parked its item {slug} in review, {why}"),
            );
            true
        }
        3 => false,
        _ => {
            // lossy: a backoff mark; one not written only retries the close a pass early
            let _ = std::fs::write(marker, "");
            note(ctx, &format!("close: {target}: its item {slug} could not be parked in review ({why}); the nudge carries it"));
            false
        }
    }
}

/// The page for a window close that failed. Once per session: nothing escalates a DONE, LANDED or
/// CHAT row any more (#2806), so this page is the only one it gets. One agent-notify refused is not
/// recorded in .close-paged, so the next check tries it again.
fn close_page(ctx: &Ctx, sid: &str, target: &str, fact: &str) {
    let paged = ctx.ledger.join(".close-paged");
    if has_line(&paged, sid) {
        return;
    }
    let taken = sys::page(&[
        "-p",
        "high",
        "-k",
        "decision",
        "-t",
        &format!("{target}: its window will not close"),
        "-r",
        &format!("tmux:{target}"),
        &format!(
            "Closing the window of {target} failed ({fact}). Look at it and close it by hand."
        ),
    ]);
    if !taken {
        return;
    }
    sys::report_write(&paged, sys::append(&paged, format!("{sid}\n")));
    note(
        ctx,
        &format!("close-failed: {target}: paged, closing its window failed ({fact})"),
    );
}

/// When agent-panel's list shows the pane's session went idle: its first entry for the pane that
/// carries one.
fn idle_since(list: &str, pane: &str) -> Option<i64> {
    for v in fleet_base::json::stream(list) {
        let Ok((v, _)) = v else {
            return None;
        };
        if v.at("pane").as_str() == Some(pane) {
            match v.at("idle_since") {
                Value::Null | Value::Bool(false) => continue,
                s => return s.as_f64().map(|f| f as i64),
            }
        }
    }
    None
}

/// Whether a live idle_since still matches the pass's reading: it is quiet FLEET_IDLE_CLOSE_MIN,
/// or it began no later than `quiet_from` (the pass's own idle start: idle_min is floored and the
/// pass read it before generated_epoch, so its own reading needs no slack). Only a verdict before the timer leans on the second (requeued, ar-10637: dispatch holds
/// its item while it lives, so it closes under the timer); a later idle_since is activity since
/// the pass read it, which is what the re-read guards against.
fn quiet_still(now: i64, since: i64, idle_close_min: i64, quiet_from: Option<i64>) -> bool {
    (now - since) / 60 >= idle_close_min || quiet_from.is_some_and(|q| since <= q)
}

/// False when agent-panel, read now, shows the pane's session active since the pass read it
/// (quiet_still). The verdict rests on idle readings the pass collected at its start, a minute or
/// more before close_sample acts: hub/dotfiles:1 was closed at 18:19Z on 2026-11-30, within two
/// minutes of the human typing into it. No row for the pane (its claude gone, or a list that
/// failed) is no news of activity, so the verdict stands: a failed source already blinds the pass's
/// own row.
fn still_quiet(ctx: &Ctx, host: &str, at: &str, target: &str, quiet_from: Option<i64>) -> bool {
    let out = sys::run(sys::pane_run(ctx, host, &["agent-panel", "list", "--json"]));
    let Some(since) = idle_since(&out.out, at) else {
        return true;
    };
    if quiet_still(now(), since, ctx.idle_close_min, quiet_from) {
        return true;
    }
    let hm = fleet_base::clock::utc_z(since);
    note(
        ctx,
        &format!(
            "close: {target}: active since this pass read it (idle since {}Z), kept",
            &hm[11..16]
        ),
    );
    false
}

/// Set each of the session's open asks to reopen it on the answer, as the closing session itself
/// would (CLAUDE_CODE_SESSION_ID names it to agent-ask). Fails when fewer ids were read than the
/// row's `asks` counts, so an ask the blockers do not name is never left without its session, and
/// on the first that cannot be set: answered meanwhile or no session named. An ask with its own
/// resume counts as set: the answer runs it. `asks`, not `own_asks`: an ask a queue item holds (its
/// ask:<id> tag) is in own_asks but not in the blockers, and needs no reopen: the queue restarts
/// that item on the answer (ar-4271: lab/dotfiles-agent-4 refused its close every pass on ask
/// poGHJB).
fn reopen_own_asks(sid: &str, asks: &str, nasks: i64) -> bool {
    let ids: Vec<&str> = if asks == "-" {
        vec![]
    } else {
        asks.split(',').collect()
    };
    if (ids.len() as i64) < nasks {
        return false;
    }
    ids.iter().all(|id| {
        let c = crate::ask::TOOL.call(&["reopen-on-answer", id]);
        c.env("CLAUDE_CODE_SESSION_ID", sid).run().rc == 0
    })
}

struct Row {
    sid: String,
    target: String,
    pane: String,
    close: &'static str,
    fact: String,
    asks: String,
    nasks: i64,
    /// When the pass read it quiet from (epoch seconds): the doc's generated_epoch less its idle_min.
    quiet_from: Option<i64>,
}

/// The rows due a close: the nudge close_nudge names, or WINDOW for a close typed and refused.
fn open_ask(b: &Value) -> Option<&str> {
    let id = b.as_str()?.strip_prefix("open ask ")?;
    (!id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'))
    .then_some(id)
}

fn close_rows(doc: &Doc) -> Vec<Row> {
    let read_at = doc.doc.at("generated_epoch").as_f64();
    doc.sessions()
        .iter()
        .filter_map(|r| {
            let close = doc
                .close_nudge(r)
                .or_else(|| rows::close_refused(r).then_some("WINDOW"))?;
            let asks: Vec<&str> = r
                .at("blockers")
                .items()
                .iter()
                .filter_map(open_ask)
                .collect();
            Some(Row {
                sid: clean(r.at("session_id"))?.to_string(),
                target: clean(r.at("target"))?.to_string(),
                pane: clean(r.at("pane"))?.to_string(),
                close,
                fact: rows::fact(r),
                asks: if asks.is_empty() {
                    "-".into()
                } else {
                    asks.join(",")
                },
                nasks: r.at("asks").as_f64().map_or(0, |f| f.floor() as i64),
                quiet_from: read_at
                    .zip(r.at("idle_min").as_f64())
                    .map(|(g, m)| (g - m.floor() * 60.0) as i64),
            })
        })
        .collect()
}

pub fn close_sample(ctx: &Ctx) -> i32 {
    let start = now();
    let Some(doc) = Doc::read(&ctx.state) else {
        return 0;
    };
    close_items_sample(ctx, &doc);
    // Read again: an item closed above refreshed the document, so its row may be due now.
    let Some(doc) = Doc::read(&ctx.state) else {
        return 0;
    };
    let mut acted = false;
    for row in close_rows(&doc) {
        acted |= close_one(ctx, &row, start);
    }
    if acted {
        sys::state_refresh(ctx, now() + 1);
    }
    0
}

/// Where a row's pane lives: its machine, its tmux server, and `<server>/<pane>` for agent-panel.
struct Place<'a> {
    host: &'a str,
    server: &'a str,
    at: String,
}

/// One row due a close: its window closed or its close typed. True when it acted.
fn close_one(ctx: &Ctx, row: &Row, start: i64) -> bool {
    let (sid, pane) = (row.sid.as_str(), row.pane.as_str());
    if sid.contains('/') || sid == "." || sid == ".." {
        return false;
    }
    let host = sys::pane_host(&row.target);
    let server = sys::pane_server(&row.target);
    if server.is_empty() || !pane.starts_with('%') || (host != "-" && !sys::hosts_ok(ctx)) {
        return false;
    }
    let Some(st) = sys::pane_state(ctx, host, server, pane) else {
        return false;
    };
    let Some(screen) = sys::capture(ctx, host, server, pane) else {
        return false;
    };
    let Some(how) = close_how(ctx, row, start, st.in_mode, &screen) else {
        return false;
    };
    let p = Place {
        host,
        server,
        at: format!("{server}/{pane}"),
    };
    if how.is_empty() {
        type_close(ctx, row, &p)
    } else {
        close_window(ctx, row, &p, &how, &st, &screen)
    }
}

/// Why the window is closed in place of a typed close: empty to type one, None to leave the row
/// (a close typed under FLEET_IDLE_CLOSE_MIN ago).
fn close_how(ctx: &Ctx, row: &Row, start: i64, in_mode: bool, screen: &str) -> Option<String> {
    Some(match row.close {
        "PARKED" => "parked: its claude is gone and nothing is left to land, so there is no prompt to type into".to_string(),
        "WINDOW" => {
            let at = std::fs::metadata(ctx.ledger.join(".closed").join(&row.sid))
                .and_then(|m| m.modified())
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            if start - at < ctx.idle_close_min * 60 {
                return None;
            }
            format!(
                "still due {}m after its close was typed",
                ctx.idle_close_min
            )
        }
        _ if in_mode || !idle_prompt(screen) => "its prompt not idle (a draft, a dialog, tmux mode or an unreadable screen), kept in its saved scrollback".to_string(),
        _ => String::new(),
    })
}

/// Whether Claude is in front with no turn running in its footer.
fn at_rest(fg: &str, screen: &str) -> bool {
    matches!(fg, "claude" | "node") && !working_footer(screen)
}

/// Close the row's window by wind-down close. True when it closed.
fn close_window(
    ctx: &Ctx,
    row: &Row,
    p: &Place,
    how: &str,
    st: &sys::PaneState,
    screen: &str,
) -> bool {
    let (sid, target, fact) = (row.sid.as_str(), row.target.as_str(), row.fact.as_str());
    // Shown (its session attached and its window the current one), not Claude in front, or a
    // turn running. tmux session_attached and window_active, read live here, are the live form
    // of the row's `attached`; session-close-overdue skips such a row (ar-4271).
    let parked = row.close == "PARKED";
    if st.shown || (!parked && !at_rest(&st.fg, screen)) {
        return false;
    }
    let failed = ctx.ledger.join(".close-failed");
    if has_line(&failed, sid) {
        close_page(ctx, sid, target, fact);
        return false;
    }
    if !parked && !still_quiet(ctx, p.host, &p.at, target, row.quiet_from) {
        return false;
    }
    if !reopen_own_asks(sid, &row.asks, row.nasks) {
        let line = format!("{sid} {}", row.asks);
        let ledger = ctx.ledger.join(".reopen-failed");
        if !has_line(&ledger, &line) {
            sys::report_write(&ledger, sys::append(&ledger, format!("{line}\n")));
            note(ctx, &format!("close: {target}: its asks ({}) could not be set to reopen it, so its window stays for the next check ({fact})", row.asks));
        }
        return false;
    }
    match sys::quiet(sys::wind_down_close(ctx, p.host, p.server, &row.pane, sid)) {
        0 => {
            note(
                ctx,
                &format!("close: {target}: closed its window, {how} ({fact})"),
            );
            true
        }
        // ssh's own failure, not the close's: the next check tries again.
        255 if p.host != "-" => {
            note(ctx, &format!("close: {target}: its machine did not answer over ssh; the next check closes its window ({fact})"));
            false
        }
        _ => {
            sys::report_write(&failed, sys::append(&failed, format!("{sid}\n")));
            note(
                ctx,
                &format!("close: {target}: closing its window failed ({fact})"),
            );
            close_page(ctx, sid, target, fact);
            false
        }
    }
}

/// Claim the row (marks.rs mark_close) and type its close. True when it typed or gave the claim back.
fn type_close(ctx: &Ctx, row: &Row, p: &Place) -> bool {
    let (sid, target, close, fact) = (row.sid.as_str(), row.target.as_str(), row.close, &row.fact);
    if !still_quiet(ctx, p.host, &p.at, target, row.quiet_from)
        || ctx.marks(|l| l.mark_close(sid, now())).is_err()
    {
        return false;
    }
    let typed = if close == "CHAT" {
        CLOSE_QUIET
    } else {
        CLOSE_AUTO
    };
    let release = || ctx.marks(|l| l.mark_release(sid, now())).is_ok();
    let min = ctx.idle_close_min;
    // --wait 0: a pane another send holds is not waited on, so the screen just read is the one
    // typed into; nothing was typed, so the claim goes back and the next check types it.
    match sys::quiet(sys::pane_run(
        ctx,
        p.host,
        &["agent-panel", "send", "--wait", "0", "--pane", &p.at, typed],
    )) {
        0 => {
            note(
                ctx,
                &format!("close: {target} {close}: typed {typed} ({fact})"),
            );
            true
        }
        3 => {
            note(ctx, &format!("close: {target} {close}: typed {typed}, but its Enter was not taken; the window close, {min}m on if it is still due, carries it"));
            true
        }
        EX_TEMPFAIL => {
            note(
                ctx,
                &format!(
                    "close: {target} {close}: another send held its pane; the next check types it"
                ),
            );
            release()
        }
        // ssh failed (255). A link dropped after the keys landed would see them typed twice, but
        // by then the pane is busy or gone, and the next check types only into an idle, empty prompt.
        255 => {
            note(ctx, &format!("close: {target} {close}: its machine did not answer over ssh; the next check types it"));
            release()
        }
        rc => {
            note(ctx, &format!("close: {target} {close}: marked, but typing {typed} failed ({rc}); the window close, {min}m on if it is still due, carries it"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::test_util::Scratch;

    fn doc(sessions: &str) -> Doc {
        Doc {
            doc: fleet_base::json::parse(&format!(r#"{{"sessions":[{sessions}]}}"#)).unwrap(),
            fin: vec![],
        }
    }

    #[test]
    fn item_rows_need_a_local_quiet_row_with_items() {
        let d = doc(
            r#"{"session_id":"a","target":"hub/d:1","close":{"items":["ar-1","ar-2"]},"idle_min":40,"age_min":50},
            {"session_id":"b","target":"hub/d:2","close":{"items":["ar-3"]},"idle_min":40,"age_min":5},
            {"session_id":"c","target":"hub/d:3","close":{"items":["ar-4"]},"bucket":"PARKED","idle_min":40,"age_min":5},
            {"session_id":"d","target":"razer@a/d:4","host":"razer","close":{"items":["ar-5"]},"idle_min":40,"age_min":50},
            {"session_id":"e","target":"hub/d:5","close":{"items":["ar-6"]},"wake":"x","idle_min":40,"age_min":50},
            {"session_id":"f\tg","target":"hub/d:6","close":{"items":["ar-7"]},"idle_min":40,"age_min":50}"#,
        );
        let got: Vec<String> = item_rows(&d, 30).iter().map(|r| r.join(" ")).collect();
        assert_eq!(got, ["a hub/d:1 ar-1", "a hub/d:1 ar-2", "c hub/d:3 ar-4"]);
    }

    #[test]
    fn close_rows_read_asks_from_blockers() {
        let d = doc(
            r#"{"session_id":"a","target":"hub/d:1","pane":"%1","bucket":"CHAT","close":{"verdict":"now"},"blockers":["open ask x1","open ask bad id","other"],"asks":2.7},
            {"session_id":"b","target":"hub/d:2","pane":"%2","bucket":"DONE","close_sent":true,"close":{"verdict":"now"}},
            {"session_id":"c","target":"hub/d:3","pane":"%3","bucket":"WORKING","close_sent":true,"close":{"verdict":"now"}}"#,
        );
        let r = close_rows(&d);
        assert_eq!(r.len(), 2);
        assert_eq!(
            (r[0].close, r[0].asks.as_str(), r[0].nasks),
            ("CHAT", "x1", 2)
        );
        assert_eq!(
            (r[1].close, r[1].asks.as_str(), r[1].nasks),
            ("WINDOW", "-", 0)
        );
    }

    #[test]
    fn a_done_row_whose_item_is_requeued_is_typed_its_close_before_the_timer() {
        // ar-10637: dotfiles-agent-5, its validate failed and requeued p122, quiet 41m, verdict now.
        let d = Doc {
            doc: fleet_base::json::parse(
                r#"{"generated_epoch":100000,"sessions":[{"session_id":"a","target":"razer@hub/d:5","pane":"%5","bucket":"DONE","idle_min":41.7,"item":{"slug":"p122","is":"moved","at":"queued"},"close":{"verdict":"now"}}]}"#,
            )
            .unwrap(),
            fin: vec!["DONE".into()],
        };
        let r = close_rows(&d);
        let q = 100000 - 41 * 60;
        assert_eq!((r.len(), r[0].close, r[0].quiet_from), (1, "DONE", Some(q)));
        // Acting two minutes after the pass: the idle start it read (floored, so up to 59s before q) is still quiet.
        let at = 100000 + 120;
        assert!(quiet_still(at, q - 59, 60, r[0].quiet_from));
        assert!(quiet_still(at, q, 60, r[0].quiet_from));
        // Code review: any idle start after the pass's reading is activity, with no minute of slack.
        assert!(!quiet_still(at, q + 30, 60, r[0].quiet_from));
        // Typed into since the pass read it: kept, even though the row read idle under the timer.
        assert!(!quiet_still(at, 100000 + 60, 60, r[0].quiet_from));
        // A row read idle 0 keeps that guard too.
        assert!(!quiet_still(at, 100000 + 30, 60, Some(100000)));
        // No pass reading (a doc without generated_epoch): only the timer closes.
        assert!(!quiet_still(at, q, 60, None));
        assert!(quiet_still(at, at - 3600, 60, None));
        assert_eq!(close_rows(&doc(r#"{"session_id":"a","target":"hub/d:1","pane":"%1","bucket":"CHAT","idle_min":5,"close":{"verdict":"now"}}"#))[0].quiet_from, None);
    }

    #[test]
    fn idle_since_takes_the_first_entry_for_the_pane_that_has_one() {
        let list = "{\"pane\":\"s/%1\"}\n{\"pane\":\"s/%2\",\"idle_since\":5}\n{\"pane\":\"s/%1\",\"idle_since\":9}\n";
        assert_eq!(idle_since(list, "s/%1"), Some(9));
        assert_eq!(idle_since(list, "s/%3"), None);
        assert_eq!(idle_since("not json", "s/%1"), None);
    }

    #[test]
    fn reopen_refuses_fewer_ids_than_the_row_counts() {
        assert!(!reopen_own_asks("s", "-", 1));
        assert!(reopen_own_asks("s", "-", 0));
    }

    fn row(close: &'static str) -> Row {
        Row {
            sid: "s1".into(),
            target: "hub/d:1".into(),
            pane: "%1".into(),
            close,
            fact: "f".into(),
            asks: "-".into(),
            nasks: 0,
            quiet_from: None,
        }
    }

    #[test]
    fn a_failed_item_closes_mark_never_leaves_its_directory() {
        assert_eq!(item_key("s1", "ar-1"), Some("s1.ar-1".into()));
        for (sid, slug) in [
            ("a/b", "x"),
            ("a", "b/c"),
            ("a", ".b"),
            ("", "x"),
            ("a", ""),
        ] {
            assert_eq!(item_key(sid, slug), None, "{sid:?} {slug:?}");
        }
    }

    #[test]
    fn a_refused_done_says_what_closes_the_item_instead() {
        let why = |rc, out: &str| {
            park_why(&sys::Out {
                rc,
                out: out.into(),
            })
        };
        assert!(why(7, "whose cause").starts_with("its PR waits"));
        assert!(why(6, "a red whose cause is open").starts_with("its cause is still red"));
        assert!(why(6, "trips").starts_with("its watch still trips"));
    }

    #[test]
    fn a_typed_close_gets_the_whole_timer_before_its_window_goes() {
        let d = Scratch::new("close-how");
        let c = ctx(&d.0);
        let start = now();
        let how = |close, start, in_mode| close_how(&c, &row(close), start, in_mode, "");
        let rule = "─".repeat(9);
        let idle = format!("talk\n{rule}\n❯ \n{rule}\n");
        let typed = |in_mode| close_how(&c, &row("DONE"), start, in_mode, &idle);
        assert_eq!(typed(false).as_deref(), Some(""), "typed at an idle prompt");
        assert!(typed(true).is_some_and(|w| w.starts_with("its prompt not idle")));
        assert_eq!(
            how("WINDOW", start, false),
            None,
            "no mark of a typed close"
        );
        let mark = c.ledger.join(".closed");
        std::fs::create_dir_all(&mark).unwrap();
        std::fs::write(mark.join("s1"), "").unwrap();
        let typed = std::fs::metadata(mark.join("s1"))
            .and_then(|m| m.modified())
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert_eq!(how("WINDOW", typed + 30 * 60 - 1, false), None);
        assert_eq!(
            how("WINDOW", typed + 30 * 60, false).as_deref(),
            Some("still due 30m after its close was typed")
        );
        assert!(how("PARKED", start, false).unwrap().starts_with("parked: "));
        for in_mode in [true, false] {
            assert!(
                how("DONE", start, in_mode)
                    .unwrap()
                    .starts_with("its prompt not idle"),
                "an unreadable screen is never typed into"
            );
        }
    }

    #[test]
    fn a_window_is_at_rest_only_with_claude_in_front() {
        assert!(at_rest("claude", ""));
        assert!(at_rest("node", ""));
        assert!(!at_rest("nvim", ""));
        assert!(!at_rest("zsh", ""));
    }

    #[test]
    fn a_session_is_recorded_by_its_whole_line() {
        let d = Scratch::new("close-line");
        let p = d.0.join("f");
        assert!(!has_line(&p, "s1"));
        std::fs::write(&p, "s10\ns2\n").unwrap();
        assert!(!has_line(&p, "s1"));
        assert!(has_line(&p, "s2"));
    }

    #[test]
    fn a_row_that_names_no_safe_pane_is_left() {
        let d = Scratch::new("close-one");
        let c = ctx(&d.0);
        for sid in ["a/b", ".", ".."] {
            let r = Row {
                sid: sid.into(),
                ..row("DONE")
            };
            assert!(!close_one(&c, &r, now()), "{sid}");
        }
        let r = Row {
            pane: "1".into(),
            ..row("DONE")
        };
        assert!(!close_one(&c, &r, now()));
    }

    #[test]
    fn a_row_quiet_for_exactly_the_close_time_is_ready() {
        let d = doc(
            r#"{"session_id":"a","target":"hub/d:1","close":{"items":["ar-1"]},"idle_min":30,"age_min":30}"#,
        );
        assert_eq!(item_rows(&d, 30).len(), 1);
        assert!(item_rows(&d, 31).is_empty());
    }
}
