//! What an `ask:<id>[=<option>[+<option>]]` hold waits on: the ask's own file under the asks root
//! (`<root>/<project>/<id>.md`), its `status:`, `answer:` and `options:` read through agent-core's
//! [`Ask`], the one reader of an ask file, so the queue reads an ask as agent-ask does. The decision
//! is a pure function of the ask and of `answer-names` (agent-ask's own reading of which option an
//! answer names), so it is tested with neither.

use agent_core::asks::{find, Ask};
use std::path::Path;
use std::process::{Command, Stdio};

/// Strip one trailing sentence mark, as `${s%[.,;:!]}` does.
fn bare(s: &str) -> &str {
    s.strip_suffix(['.', ',', ';', ':', '!']).unwrap_or(s)
}

/// An id as an ask has one: letters, digits, `_` and `-`.
pub fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The ask `id` (no `=option`) under `root`, or None for no such ask or an id no ask has.
pub fn read(root: &Path, id: &str) -> Option<Ask> {
    if !is_id(id) {
        return None;
    }
    Ask::read(&find(root, id)?)
}

/// The ask's answer vocabulary, one entry an option ([`Ask::options`]); none when it offers none.
pub fn options(ask: &Ask) -> Vec<String> {
    ask.options().into_iter().map(String::from).collect()
}

/// The options as `$(...)` hands them on: joined by newlines, trailing newlines gone, so an ask
/// with no usable options is the empty string.
pub fn options_text(opts: &[String]) -> String {
    opts.join("\n").trim_end_matches('\n').to_string()
}

/// An option's first word without a trailing sentence mark: the word an answer is matched on.
pub fn option_word(opt: &str) -> &str {
    let w = opt.trim_start_matches(' ').split(' ').next().unwrap_or("");
    bare(w)
}

/// agent-ask's answer-names could not be read.
#[derive(Debug)]
pub struct Unreadable;

/// What `agent-ask answer-names <id>` says (its stdout, trailing newlines gone); `Err` when it
/// cannot be read, so a failed read is no answer naming another option.
pub type Names<'a> = &'a dyn Fn(&str) -> Result<String, Unreadable>;

/// Run `<ask_bin> answer-names <id>` with the asks root in `AGENT_ASK_ROOT`.
pub fn answer_names(ask_bin: &str, root: &Path, id: &str) -> Result<String, Unreadable> {
    let out = crate::output(
        Command::new(ask_bin)
            .args(["answer-names", id])
            .env("AGENT_ASK_ROOT", root)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map_err(|_| Unreadable)?;
    if !out.status.success() {
        return Err(Unreadable);
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string())
}

/// Whether the sheet row of ask `id` is still open (agent-ask's `route::row_open`).
pub type Rows<'a> = &'a dyn Fn(&str) -> bool;

/// What `pending` says of a routed ask whose sheet row is still open: it holds, and is not dead.
pub const ROUTED_OPEN: &str = "routed to the human's sheet, its row open";

/// Why the ask `spec` (`<id>[=<option>[+<option>]]`) still holds an item: empty once it is
/// answered, with one of those options when named. `root` is None for an asks root that is no
/// directory (a host whose asks are not synced: never "no such ask", which reads dead).
pub fn pending(root: Option<&Path>, spec: &str, names: Names) -> String {
    pending_on(root, spec, names, &crate::ask::route::row_open)
}

/// `pending` with the sheet rows read through `rows`. A routed ask (cancelled with a `routed_row:`)
/// stands for the human's act, not a decision: it holds while its row is open, and its row's close
/// (or the `done` answer that close records) releases the item whatever option the tag names, since
/// the act is no option (ar-8849). One cancelled after it was routed stands for nothing: dead.
fn pending_on(root: Option<&Path>, spec: &str, names: Names, rows: Rows) -> String {
    let (id, want) = match spec.split_once('=') {
        Some((i, w)) => (i, w),
        None => (spec, ""),
    };
    if !is_id(id) {
        return "not an ask id".into();
    }
    let Some(root) = root.filter(|r| r.is_dir()) else {
        return "asks unreadable".into();
    };
    let Some(ask) = read(root, id) else {
        return "no such ask".into();
    };
    let st = ask.get("status");
    if ask.routed() && ask.get("routed_cancelled").is_empty() {
        return if rows(ask.get("routed_row")) {
            ROUTED_OPEN.into()
        } else {
            String::new()
        };
    }
    if st != "answered" {
        return if st.is_empty() { "unreadable" } else { st }.into();
    }
    // Any answer releases: the human's, the judge's or an agent's. Who may answer is agent-ask's
    // call, so the gate does not ask again.
    let act_done = !ask.get("routed_row").is_empty() && ask.get("answered_by") == "hold";
    if want.is_empty() || act_done {
        return String::new();
    }
    named_want(&ask, id, want, names)
}

/// Why an answered ask still holds an item that waits on option(s) `want`: empty when the answer
/// picks one of them, by its first word, by the option agent-ask says it names, or as free text
/// for a want the ask offers.
fn named_want(ask: &Ask, id: &str, want: &str, names: Names) -> String {
    let ans = bare(ask.get("answer").split(' ').next().unwrap_or("")).to_string();
    let said = || if ans.is_empty() { "nothing" } else { &ans };
    let want_l = want.to_lowercase();
    let wrapped = format!("+{want_l}+");
    let opts = options(ask);
    // A decision sheet's line or project gate is no option, so no answer picks it: answered, it
    // reads dead and fleet-dispatch settles it. Only on an ask whose options leave the word out.
    if want_l == "line" || want_l == "project" {
        let words: Vec<String> = opts.iter().map(|o| option_word(o).to_lowercase()).collect();
        if words.iter().any(|w| !w.is_empty()) && !words.contains(&want_l) {
            return format!("answered {}, not {want}", said());
        }
    }
    if wrapped.contains(&format!("+{}+", ans.to_lowercase())) {
        return String::new();
    }
    if !ans.is_empty() && !options_text(&opts).is_empty() {
        let Ok(named) = names(id) else {
            return format!("answered {ans}, its option unreadable");
        };
        // Free text releases only a want the ask offers.
        if named.is_empty() {
            for o in &opts {
                let w = option_word(o.trim()).to_lowercase();
                if wrapped.contains(&format!("+{w}+")) {
                    return String::new();
                }
            }
        }
        if !named.contains('\n') && wrapped.contains(&format!("+{}+", named.to_lowercase())) {
            return String::new();
        }
    }
    format!("answered {}, not {want}", said())
}

/// Whether `why` (an answer of `pending`) can never change: an ask goes pending -> answered |
/// cancelled and stays there, so a cancelled ask, one answered with another option or with
/// nothing, and an id no ask has hold an item for good.
pub fn dead(why: &str) -> bool {
    why.starts_with("cancelled")
        || why == "no such ask"
        || why == "not an ask id"
        || (why.starts_with("answered ") && why.contains(", not "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn ask(status: &str, answer: Option<&str>, options: Option<&str>) -> String {
        let mut t = format!("---\nid: X1\nstatus: {status}\n");
        if let Some(o) = options {
            t += &format!("options: {o}\n");
        }
        if let Some(a) = answer {
            t += &format!("answer: {a}\n");
        }
        t + "---\nbody\n"
    }

    fn root_with(name: &str, text: &str) -> Scratch {
        let s = Scratch::new(name);
        write(&s.0.join("proj/X1.md"), text);
        s
    }

    fn no_names(_: &str) -> Result<String, Unreadable> {
        Ok(String::new())
    }

    fn why(s: &Scratch, spec: &str) -> String {
        pending(Some(&s.0), spec, &no_names)
    }

    #[test]
    fn a_pending_or_cancelled_ask_holds_and_says_its_status() {
        let s = root_with("ask-st", &ask("pending", None, None));
        assert_eq!(why(&s, "X1"), "pending");
        let s = root_with("ask-st2", &ask("cancelled", None, None));
        assert_eq!(why(&s, "X1"), "cancelled");
        assert!(dead(&why(&s, "X1")));
    }

    fn routed(extra: &str) -> String {
        format!("---\nid: X1\nstatus: cancelled\noptions: search|capture|hold\nrouted_row: X1\n{extra}---\nbody\n")
    }

    #[test]
    fn a_routed_ask_holds_while_its_row_is_open_and_its_close_releases_any_want() {
        let s = root_with("ask-routed", &routed(""));
        let open = |_: &str| true;
        let shut = |_: &str| false;
        let said = pending_on(Some(&s.0), "X1", &no_names, &open);
        assert_eq!(said, ROUTED_OPEN);
        assert!(
            !dead(&said),
            "a routed ask is cancelled, but its open row is the act still to do"
        );
        assert_eq!(pending_on(Some(&s.0), "X1", &no_names, &shut), "");
        assert_eq!(pending_on(Some(&s.0), "X1=capture", &no_names, &shut), "");
        // The row's close records `done` by `hold`: no option, yet the act it stood for is done.
        let s = root_with(
            "ask-routed-done",
            "---\nid: X1\nstatus: answered\noptions: search|capture|hold\nrouted_row: X1\nanswer: done\nanswered_by: hold\n---\n",
        );
        assert_eq!(pending_on(Some(&s.0), "X1=capture", &no_names, &open), "");
    }

    #[test]
    fn a_routed_ask_cancelled_again_stands_for_nothing() {
        let s = root_with(
            "ask-unrouted",
            &routed("routed_cancelled: 2026-12-10T00:00:00Z\n"),
        );
        let said = pending_on(Some(&s.0), "X1", &no_names, &|_: &str| true);
        assert_eq!(said, "cancelled");
        assert!(dead(&said));
    }

    #[test]
    fn a_status_less_ask_is_unreadable_and_not_dead() {
        let s = root_with("ask-unread", "---\nid: X1\n---\n");
        assert_eq!(why(&s, "X1"), "unreadable");
        assert!(!dead("unreadable"));
    }

    #[test]
    fn any_answer_releases_an_ask_that_names_no_option() {
        let s = root_with(
            "ask-any",
            &ask("answered", Some("stop it"), Some("go|stop")),
        );
        assert_eq!(why(&s, "X1"), "");
    }

    #[test]
    fn a_named_option_releases_only_on_its_answer() {
        let s = root_with(
            "ask-opt",
            &ask("answered", Some("go. later"), Some("go|stop")),
        );
        assert_eq!(why(&s, "X1=go"), "");
        assert_eq!(why(&s, "X1=GO+stop"), "");
        // agent-ask names the option an answer picks: "go", so "stop" is not it.
        let go = |_: &str| Ok("go".to_string());
        let said = pending(Some(&s.0), "X1=stop", &go);
        assert_eq!(said, "answered go, not stop");
        assert!(dead(&said));
    }

    #[test]
    fn an_empty_answer_names_nothing() {
        let s = root_with("ask-none", &ask("answered", Some(""), Some("go|stop")));
        assert_eq!(why(&s, "X1=go"), "answered nothing, not go");
    }

    #[test]
    fn free_text_releases_a_want_the_ask_offers_through_its_option_words() {
        let s = root_with(
            "ask-free",
            &ask("answered", Some("hmm"), Some("go now|stop")),
        );
        assert_eq!(why(&s, "X1=go"), "");
        assert_eq!(why(&s, "X1=wait"), "answered hmm, not wait");
    }

    #[test]
    fn answer_names_decides_a_free_text_answer_and_its_failure_holds() {
        let s = root_with("ask-names", &ask("answered", Some("sure"), Some("go|stop")));
        let one = |_: &str| Ok("stop".to_string());
        assert_eq!(pending(Some(&s.0), "X1=stop", &one), "");
        let many = |_: &str| Ok("go\nstop".to_string());
        assert_eq!(
            pending(Some(&s.0), "X1=stop", &many),
            "answered sure, not stop"
        );
        let fail = |_: &str| Err(Unreadable);
        assert_eq!(
            pending(Some(&s.0), "X1=stop", &fail),
            "answered sure, its option unreadable"
        );
        assert!(!dead("answered sure, its option unreadable"));
    }

    #[test]
    fn a_sheets_line_or_project_gate_is_no_option_unless_the_ask_offers_it() {
        let s = root_with("ask-sheet", &ask("answered", Some("go"), Some("go|stop")));
        assert_eq!(why(&s, "X1=line"), "answered go, not line");
        let s = root_with("ask-sheet2", &ask("answered", Some("go"), Some("go|line")));
        assert_eq!(why(&s, "X1=line+go"), "");
        let s = root_with("ask-sheet3", &ask("answered", Some("go"), None));
        assert_eq!(why(&s, "X1=line"), "answered go, not line");
    }

    #[test]
    fn an_unknown_id_a_bad_id_and_a_missing_root_are_told_apart() {
        let s = root_with("ask-miss", &ask("pending", None, None));
        assert_eq!(why(&s, "Zzz"), "no such ask");
        assert!(dead("no such ask"));
        assert_eq!(why(&s, "bad id"), "not an ask id");
        assert!(dead("not an ask id"));
        assert_eq!(
            pending(Some(&s.0.join("nowhere")), "X1", &no_names),
            "asks unreadable"
        );
        assert_eq!(pending(None, "X1", &no_names), "asks unreadable");
        assert!(!dead("asks unreadable"));
    }

    #[test]
    fn options_split_on_the_bar_as_agent_ask_reads_them_and_an_empty_line_is_no_option() {
        let opts = |t: &str| options(&Ask::parse(t));
        assert_eq!(opts("options: a one|b|\n"), ["a one", "b"]);
        assert_eq!(opts("none\n"), Vec::<String>::new());
        assert_eq!(options_text(&opts("options: \n")), "");
        assert_eq!(option_word("Go. now"), "Go");
        assert_eq!(option_word(" go: now"), "go");
    }

    #[test]
    fn a_spaced_option_still_matches_on_its_first_word() {
        let s = root_with(
            "ask-spaced",
            &ask("answered", Some("hmm"), Some(" go now| stop")),
        );
        assert_eq!(why(&s, "X1=stop"), "");
        assert_eq!(why(&s, "X1=line"), "answered hmm, not line");
    }

    #[test]
    fn the_first_project_dir_wins_and_a_bad_id_reads_nothing() {
        let s = Scratch::new("ask-find");
        write(&s.0.join("b/X1.md"), "status: answered\n");
        write(&s.0.join("a/X1.md"), "status: pending\n");
        write(&s.0.join(".hidden/X2.md"), "status: pending\n");
        assert_eq!(why(&s, "X1"), "pending");
        assert_eq!(why(&s, "X2"), "no such ask");
        assert!(read(&s.0, "../X1").is_none());
    }
}
