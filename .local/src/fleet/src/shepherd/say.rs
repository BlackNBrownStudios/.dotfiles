//! `say`: a pass's nudge, typed into the row's pane by agent-panel send (the one typer, under its
//! pane lock) on the row's machine (pane_run), then claimed in the ledger (marks.rs). The mark comes
//! after the send, not before as for a SendMessage, so a worker that did not answer leaves the row
//! unmarked for the next pass instead of nudged with nothing delivered (ar-3987).

use super::ledger::{die, note};
use super::marks::Refused;
use super::rows::{self, Doc};
use super::screen::idle_prompt;
use super::sys;
use super::Ctx;
use fleet_base::json::Value;

/// The head of every nudge, its typed-prefixes.conf line: without it the nudge reads as the human,
/// and agent-ask settle-session took one for the human's answer and dropped the session from its
/// ask (ar-6756).
const NUDGE: &str = "Shepherd nudge: ";
use fleet_base::call::EX_TEMPFAIL;
const USAGE: &str =
    r#"usage: fleet-shepherd say <host>@<server>/%<pane>|<target> [--fact <fact>] "<text>""#;

/// Whether the pane is in no tmux mode at an idle prompt. A pane in a mode (copy mode, the choose-tree
/// picker, stacked) that no client shows, its session detached or its window not the current one, is
/// left first with leave_mode on its own machine (`copy-mode -q` resets every mode, where `send-keys -X
/// cancel` does nothing in tree mode; ar-3949: hub/dotfiles:11 sat skipped 4.5h). A shown pane keeps its
/// mode. A worker's pane is left too: the shepherd moves between machines, and one it could not leave
/// was never nudged, so never taken over (ar-11566: 5h STALLED). The caller has checked the pane quiet.
pub fn pane_takes_keys(ctx: &Ctx, host: &str, server: &str, pane: &str) -> bool {
    let Some(st) = sys::pane_state(ctx, host, server, pane) else {
        return false;
    };
    if st.in_mode {
        if st.shown || !sys::leave_mode(ctx, host, server, pane) {
            return false;
        }
        let on = if host == "-" {
            String::new()
        } else {
            format!("{host}@")
        };
        // Not the verb "takeover": stats.rs counts that verb, and this line is no takeover (ar-4619).
        note(
            ctx,
            &format!("mode-left: {on}{server}/{pane}: left its tmux mode on an unwatched pane"),
        );
    }
    idle_prompt(&sys::capture(ctx, host, server, pane).unwrap_or_default())
}

/// A row field as say reads it: its text, tabs and newlines as spaces, `-` when empty.
fn field(v: &Value) -> String {
    let t = match v {
        Value::Null | Value::Bool(false) => String::new(),
        v => rows::tostring(v).replace(['\t', '\n'], " "),
    };
    if t.is_empty() {
        "-".into()
    } else {
        t
    }
}

/// The one row `rf` names: `[sid, target, pane, fact]`, else the count that matched.
fn match_row(doc: &Doc, rf: &str) -> Result<[String; 4], usize> {
    let hits: Vec<&Value> = doc
        .sessions()
        .iter()
        .filter(|r| {
            r.at("target").as_str().is_some_and(|t| t == rf)
                || (r.at("target").as_str().is_some() && rows::say_ref(r) == rf)
        })
        .collect();
    match hits[..] {
        [r] => Ok([
            field(r.at("session_id")),
            field(r.at("target")),
            field(r.at("pane")),
            field(r.at("fact")),
        ]),
        _ => Err(hits.len()),
    }
}

/// say's words: `<ref> [--fact <fact>] <text>`, the fact empty when not given.
fn say_args(words: &[String]) -> Result<(&str, &str, &str), &'static str> {
    let rf = words.first().map_or("", String::as_str);
    let mut rest = words.get(1..).unwrap_or_default();
    let mut fact = "";
    if rest.first().is_some_and(|w| w == "--fact") {
        fact = rest.get(1).map_or("", String::as_str);
        rest = rest.get(2..).unwrap_or_default();
        if fact.is_empty() {
            return Err("say: --fact needs a fact");
        }
    }
    let text = rest.first().map_or("", String::as_str);
    if rf.is_empty() || text.is_empty() || rest.len() != 1 {
        return Err(USAGE);
    }
    if text == "<the nudge>" {
        return Err("say: write the nudge in place of <the nudge> (the shepherd skill's message for its fact)");
    }
    Ok((rf, fact, text))
}

/// A row with no session id or no fact, each `-`: a nudge to it could not be marked as sent.
fn unmarkable(sid: &str, fact: &str) -> bool {
    sid == "-" || fact == "-"
}

pub fn say_op(ctx: &Ctx, words: &[String]) -> i32 {
    let (rf, fact, text) = match say_args(words) {
        Ok(a) => a,
        Err(e) => return die(e),
    };
    let mut fact = fact.to_string();
    let state = ctx.state.display();
    if std::fs::File::open(&ctx.state).is_err() {
        return die(&format!("no state document at {state}"));
    }
    let Some(doc) = Doc::read(&ctx.state) else {
        return die(&format!("unreadable state document {state}"));
    };
    let [sid, target, pane, own] = match match_row(&doc, rf) {
        Ok(row) => row,
        Err(0) => return die(&format!("say: no session row is {rf} in {state}")),
        Err(n) => {
            return die(&format!(
                "say: {n} session rows match {rf}; name its pane, <host>@<server>/%<pane>"
            ))
        }
    };
    if fact.is_empty() {
        fact = own;
    }
    if unmarkable(&sid, &fact) {
        return die(&format!(
            "say: the row {rf} has no session id or fact to mark"
        ));
    }
    let host = sys::pane_host(&target);
    let server = sys::pane_server(&target);
    if server.is_empty() || !pane.starts_with('%') {
        return die(&format!("say: {target} has no tmux pane to type into"));
    }
    if host != "-" && !sys::hosts_ok(ctx) {
        return die("say: fleet-host-run, the ssh path to a worker, is not here");
    }
    let row = Row {
        sid: &sid,
        target: &target,
        pane: &pane,
        host,
        server,
        fact: &fact,
    };
    locked_send(ctx, &row, &format!("{NUDGE}{text}"))
}

/// send under say.lock: one say at a time, and the ledger (not the state document, a minute old)
/// read under that lock, so a retry or a second call before the document refreshes types nothing
/// twice.
fn locked_send(ctx: &Ctx, row: &Row, text: &str) -> i32 {
    if std::fs::create_dir_all(&ctx.ledger).is_err() {
        return die(&format!("cannot create {}", ctx.ledger.display()));
    }
    let Ok(lock) = agent_core::files::flock(&ctx.ledger.join("say.lock")) else {
        return die(&format!("cannot lock {}/say.lock", ctx.ledger.display()));
    };
    let rc = send(ctx, row, text);
    drop(lock);
    rc
}

struct Row<'a> {
    sid: &'a str,
    target: &'a str,
    pane: &'a str,
    host: &'a str,
    server: &'a str,
    fact: &'a str,
}

/// The send and mark, under say's lock.
fn send(ctx: &Ctx, r: &Row, text: &str) -> i32 {
    let target = r.target;
    if ctx.marks(|l| l.nudged(r.sid, r.fact)) {
        eprintln!("fleet-shepherd: {target} was already nudged for this fact; nothing sent");
        return 1;
    }
    // ssh's own 255 is told apart from a pane that cannot take keys: only the first is `unreachable`.
    let rc = sys::quiet(sys::pane_tmux(
        ctx,
        r.host,
        r.server,
        &["display-message", "-p", "-t", r.pane, "#{pane_id}"],
    ));
    if r.host != "-" && rc == 255 {
        println!("unreachable: {}", r.host);
        return EX_TEMPFAIL;
    }
    if rc != 0 {
        eprintln!("fleet-shepherd: say: {target}: its pane {} is gone", r.pane);
        return 2;
    }
    if !pane_takes_keys(ctx, r.host, r.server, r.pane) {
        println!("busy: {target}: its prompt takes no keys (a draft, a dialog, a mode or a turn running); nothing sent");
        return EX_TEMPFAIL;
    }
    let at = format!("{}/{}", r.server, r.pane);
    match sys::quiet(sys::pane_run(
        ctx,
        r.host,
        &["agent-panel", "send", "--wait", "0", "--pane", &at, text],
    )) {
        0 => {
            if let Err(Refused(_, why)) = ctx.marks(|l| l.mark(r.sid, r.fact, sys::now())) {
                eprintln!("{why}");
                eprintln!("fleet-shepherd: {target}: sent, but its mark was not recorded");
                return 4;
            }
            println!("said: {target}");
            0
        }
        3 => {
            eprintln!("fleet-shepherd: {target}: typed, but its Enter was not taken; the text waits in its input box, unmarked");
            3
        }
        EX_TEMPFAIL => {
            println!("busy: {target}: another send holds its pane; nothing typed");
            EX_TEMPFAIL
        }
        255 if r.host != "-" => {
            println!("unreachable: {}", r.host);
            EX_TEMPFAIL
        }
        rc => {
            eprintln!("fleet-shepherd: {target}: typing failed (exit {rc})");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(sessions: &str) -> Doc {
        Doc {
            doc: fleet_base::json::parse(&format!(r#"{{"sessions":[{sessions}]}}"#)).unwrap(),
            fin: vec![],
        }
    }

    #[test]
    fn a_ref_names_a_row_by_target_or_by_pane() {
        let d = doc(
            r#"{"session_id":"a","target":"razer@agents/d:1","pane":"%3","fact":"f\tx"},{"session_id":"b","target":"hub/d:2","pane":"%4","fact":7},{"target":"hub/d:3"},{"target":9,"pane":"%9"}"#,
        );
        assert_eq!(
            match_row(&d, "razer@agents/%3").unwrap(),
            ["a", "razer@agents/d:1", "%3", "f x"].map(String::from)
        );
        assert_eq!(match_row(&d, "hub/d:2").unwrap()[3], "7");
        assert_eq!(
            match_row(&d, "hub/d:3").unwrap(),
            ["-", "hub/d:3", "-", "-"].map(String::from)
        );
        assert_eq!(match_row(&d, "nope"), Err(0));
        let two = doc(r#"{"target":"hub/d:1","pane":"%1"},{"target":"hub/d:1","pane":"%2"}"#);
        assert_eq!(match_row(&two, "hub/d:1"), Err(2));
    }

    #[test]
    fn say_takes_one_text_and_a_fact_only_after_its_flag() {
        let args = |w: &[&str]| {
            let w: Vec<String> = w.iter().map(|x| x.to_string()).collect();
            say_args(&w).map(|(r, f, t)| [r, f, t].map(String::from))
        };
        assert_eq!(
            args(&["h/%1", "hi"]),
            Ok(["h/%1", "", "hi"].map(String::from))
        );
        assert_eq!(
            args(&["h/%1", "--fact", "f", "hi"]),
            Ok(["h/%1", "f", "hi"].map(String::from))
        );
        assert_eq!(args(&["h/%1", "--fact"]), Err("say: --fact needs a fact"));
        for w in [
            &[][..],
            &["h/%1"],
            &["", "hi"],
            &["h/%1", ""],
            &["h/%1", "two", "words"],
            &["h/%1", "--fact", "f"],
        ] {
            assert_eq!(args(w), Err(USAGE), "{w:?}");
        }
        assert!(args(&["h/%1", "<the nudge>"]).is_err_and(|e| e.contains("write the nudge")));
    }

    #[test]
    fn a_row_missing_its_session_or_its_fact_cannot_be_marked() {
        assert!(!unmarkable("sid", "NEEDS x"));
        assert!(unmarkable("-", "NEEDS x"));
        assert!(unmarkable("sid", "-"));
    }
}
