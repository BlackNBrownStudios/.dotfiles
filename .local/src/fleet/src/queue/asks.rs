//! What an `ask:<id>[=<option>[+<option>]]` hold waits on: the ask's own file under the asks root
//! (`<root>/<project>/<id>.md`), its `status:`, `answer:` and `options:` read through agent-core's
//! [`Ask`], the one reader of an ask file, so the queue reads an ask as agent-ask does. The decision
//! is a pure function of the ask.

use agent_core::asks::{find, Ask};
use fleet_base::json::Value;
use std::path::Path;

/// Strip one trailing sentence mark, as `${s%[.,;:!]}` does.
pub(crate) fn bare(s: &str) -> &str {
    s.strip_suffix(['.', ',', ';', ':', '!']).unwrap_or(s)
}

/// An id as an ask has one: letters, digits, `_` and `-`.
pub fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The asks an item waits on: its `ask` field, its `merge_ask` (`<id> <head sha>`, the approval
/// agent-land waits on) and each ask gate tag, `ask/<id>[/...]` or `ask:<id>[=...]`.
pub fn item_asks(i: &Value) -> Vec<String> {
    let mut v: Vec<String> = i
        .str_at("tags")
        .split(' ')
        .filter_map(super::gatetag::ask_id)
        .collect();
    v.extend(
        i.str_at("merge_ask")
            .split_whitespace()
            .next()
            .map(String::from),
    );
    if i.at("ask").truthy() {
        v.insert(0, i.at("ask").text());
    }
    v
}

/// [`item_asks`] without the `merge_ask`: the asks that hold the item itself, not the approval to land it.
pub fn item_asks_held(i: &Value) -> Vec<String> {
    let merge = i
        .str_at("merge_ask")
        .split_whitespace()
        .next()
        .map(String::from);
    let mut v = item_asks(i);
    v.retain(|a| Some(a) != merge.as_ref());
    v
}

/// The ask `id` (no `=option`) under `root`, or None for no such ask or an id no ask has.
pub fn read(root: &Path, id: &str) -> Option<Ask> {
    if !is_id(id) {
        return None;
    }
    Ask::read(&find(root, id)?)
}

/// What the store says of one ask, whatever a gate on it makes of that.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    /// Its `status:`, [`NO_ASK`] when no file has the id, or [`UNREADABLE`].
    pub status: String,
    /// Its `answered_by:`, empty while it is open and on a legacy answer.
    pub by: String,
    /// Its `answered_at:`.
    pub at: String,
}

/// [`Said::status`] of an id no ask has, in a store that can be read.
pub const NO_ASK: &str = "none";
/// [`Said::status`] when the store, or the ask's own file, cannot be read.
pub const UNREADABLE: &str = "unreadable";

/// What the store at `root` says of ask `id`.
pub fn said(root: &Path, id: &str) -> Said {
    let bare = |status: &str| Said {
        status: status.into(),
        by: String::new(),
        at: String::new(),
    };
    if std::fs::read_dir(root).is_err() {
        return bare(UNREADABLE);
    }
    let Some(file) = find(root, id) else {
        return bare(NO_ASK);
    };
    match Ask::read(&file) {
        Some(a) if !a.get("status").is_empty() => Said {
            status: a.get("status").into(),
            by: a.get("answered_by").into(),
            at: a.get("answered_at").into(),
        },
        _ => bare(UNREADABLE),
    }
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

/// The first words of an option that wait instead of deciding: an answer of one leaves the work
/// where it was, so a gate on the ask must not release on it (ar-9073).
const WAIT_WORDS: [&str; 3] = ["hold", "wait", "pause"];

/// The option words of a row's gate on an ask that release it: the wait words (`hold`) go, so an
/// ask answered `hold` leaves `ask/<id>/hold/now` held. An ask whose every named option waits keeps
/// them all: a gate never becomes unsatisfiable by this rule.
pub fn releasing<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let rel: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !WAIT_WORDS.contains(&w.to_lowercase().as_str()))
        .collect();
    if rel.is_empty() {
        words.to_vec()
    } else {
        rel
    }
}

/// The options the answer of ask `id` under `root` names ([`Ask::answer_names`]), lower case; none for no
/// such ask.
pub fn answer_names(root: &Path, id: &str) -> Vec<String> {
    let names = read(root, id).map(|a| a.answer_names());
    lower(names.unwrap_or_default())
}

fn lower(names: Vec<String>) -> Vec<String> {
    names.iter().map(|n| n.to_lowercase()).collect()
}

/// Why the ask `spec` (`<id>[=<option>[+<option>]]`) still holds an item: empty once it is
/// answered, with one of those options when named. `root` is None for an asks root that is no
/// directory (a host whose asks are not synced: never "no such ask", which reads dead). `notes`
/// is the notes dir whose sheets a routed ask's row is on (`sheet_rows::notes_dir`).
pub fn pending(root: Option<&Path>, notes: &Path, spec: &str) -> String {
    // gate: aq-ask-pending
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
    if ask.get("status") != "answered" {
        return unanswered(&ask, notes);
    }
    // An answer that may reopen other rows in the asker's place holds until its delivery has run:
    // delivery gates the asker `#after/<row>` and returns its items behind the rows, so a pass in
    // between would promote the asker the answer did not restart (ar-10567).
    if ask.answer_reopens() && ask.delivery_open() {
        return REOPENING.into();
    }
    // Any answer releases: the human's, the judge's or an agent's. Who may answer is agent-ask's
    // call, so the gate does not ask again.
    if want.is_empty() || act_done(&ask) {
        return String::new();
    }
    named_want(&ask, want)
}

/// What `pending` says of an answered ask whose answer leads with "reopen" while its delivery is
/// still to run: it holds, and is not dead, since delivery ends the wait either way.
pub const REOPENING: &str = "reopen answer still delivering, to reopen the rows it names";

/// What `pending` says of an ask agent-ask routed to the human's sheet as an action (cancelled with
/// `routed_row:`): it stands for the act while that row is open, so it holds, and is not dead. The
/// row's close answers it `done` (agent-ask `settle_released`), which releases the item (ar-8849).
/// The open row's board id follows when a sheet has it, so the hold names the row it waits on
/// (ar-10523).
pub const ROUTED: &str = "routed to the human's sheet, waiting on its row";

/// Whether `why` (an answer of `pending`) is ROUTED, with or without its row's id.
pub fn is_routed(why: &str) -> bool {
    why.strip_prefix(ROUTED)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

/// Why an ask not answered holds an item: its status, or ROUTED and its row for a routed ask. One
/// cancelled after it was routed (`routed_cancelled:`) stands for nothing, so it reads cancelled: dead.
fn unanswered(ask: &Ask, notes: &Path) -> String {
    if ask.routed() && ask.get("routed_cancelled").is_empty() {
        return match agent_core::sheet_rows::ask_row_id(notes, ask.get("routed_row")) {
            Some(rid) => format!("{ROUTED} {rid}"),
            None => ROUTED.into(),
        };
    }
    let st = ask.get("status");
    if st.is_empty() { "unreadable" } else { st }.into()
}

/// A routed ask its row's close answered (`answer::released` records `done` by `hold`): the act is
/// done, which no option names, so it releases whatever options the tag waits on.
fn act_done(ask: &Ask) -> bool {
    !ask.get("routed_row").is_empty()
        && ask.get("routed_cancelled").is_empty()
        && ask.get("answered_by") == "hold"
}

/// Why an answered ask still holds an item that waits on option(s) `want`: empty when the answer
/// picks one of them, by its first word, by the option it names (`Ask::answer_names`), or as free text
/// for a want the ask offers.
fn named_want(ask: &Ask, want: &str) -> String {
    let ans = bare(ask.get("answer").split(' ').next().unwrap_or("")).to_string();
    let said = || if ans.is_empty() { "nothing" } else { &ans };
    let want_l = want.to_lowercase();
    let wrapped = format!("+{want_l}+");
    let opts = options(ask);
    // A decision sheet's line gate is no option, so no answer picks it: answered, it reads dead and
    // fleet-dispatch settles it. Only on an ask whose options leave the word out.
    if want_l == "line" {
        let words: Vec<String> = opts.iter().map(|o| option_word(o).to_lowercase()).collect();
        if words.iter().any(|w| !w.is_empty()) && !words.contains(&want_l) {
            return format!("answered {}, not {want}", said());
        }
    }
    if wrapped.contains(&format!("+{}+", ans.to_lowercase())) {
        return String::new();
    }
    if !ans.is_empty() && !options_text(&opts).is_empty() {
        let named = lower(ask.answer_names());
        // Free text releases only a want the ask offers.
        if named.is_empty() {
            for o in &opts {
                let w = option_word(o.trim()).to_lowercase();
                if wrapped.contains(&format!("+{w}+")) {
                    return String::new();
                }
            }
        }
        if matches!(&named[..], [one] if wrapped.contains(&format!("+{one}+"))) {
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
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn said_tells_an_unreadable_store_from_an_id_no_ask_has() {
        let s = Scratch::new("asks-said");
        let root = s.0.join("asks");
        assert_eq!(said(&root, "X1").status, UNREADABLE, "no store");
        write(
            &root.join("demo/X1.md"),
            "id: X1\nstatus: answered\nanswer: go\nanswered_at: 2027-01-02T10:00:00-0800\nanswered_by: judge\n",
        );
        write(&root.join("demo/X2.md"), "id: X2\n");
        let got = said(&root, "X1");
        assert_eq!(
            [&got.status, &got.by, &got.at],
            ["answered", "judge", "2027-01-02T10:00:00-0800"]
        );
        assert_eq!(said(&root, "X2").status, UNREADABLE, "a torn ask");
        assert_eq!(said(&root, "X3").status, NO_ASK);
    }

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

    fn why(s: &Scratch, spec: &str) -> String {
        pending(Some(&s.0), &s.0.join("notes"), spec)
    }

    #[test]
    fn a_wait_option_does_not_release_a_row_gate_unless_every_option_waits() {
        assert_eq!(releasing(&["hold", "now"]), ["now"]);
        assert_eq!(releasing(&["Wait", "go", "pause"]), ["go"]);
        assert_eq!(releasing(&["go", "defer"]), ["go", "defer"]);
        assert_eq!(releasing(&["go", "stop"]), ["go", "stop"]);
        assert_eq!(releasing(&["hold", "wait"]), ["hold", "wait"]);
        assert_eq!(releasing(&["hold"]), ["hold"]);
    }

    #[test]
    fn an_ask_answered_hold_reads_dead_for_the_releasing_option_alone() {
        let s = root_with("ask-hold", &ask("answered", Some("hold"), Some("hold|now")));
        assert_eq!(why(&s, "X1=now"), "answered hold, not now");
        assert!(dead(&why(&s, "X1=now")));
        // the item's own tag names every option: any answer wakes it
        assert_eq!(why(&s, "X1=hold+now"), "");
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
        format!("---\nid: X1\nstatus: cancelled\noptions: search|capture|hold\nrouted_row: X1\n{extra}---\n")
    }

    #[test]
    fn a_routed_ask_holds_until_its_rows_close_answers_it_and_that_answer_releases_any_want() {
        let s = root_with("ask-routed", &routed(""));
        assert_eq!(why(&s, "X1"), ROUTED);
        assert!(
            !dead(ROUTED),
            "cancelled as routed, it stands for the act still to do"
        );
        let s = root_with(
            "ask-routed-done",
            &routed("answer: done\nanswered_by: hold\n").replace("cancelled", "answered"),
        );
        assert_eq!(why(&s, "X1=capture"), "");
        let s = root_with(
            "ask-routed-again",
            &routed("routed_cancelled: 2026-12-10T00:00:00Z\n"),
        );
        assert_eq!(why(&s, "X1"), "cancelled");
        assert!(dead(&why(&s, "X1")));
    }

    // ar-10567: the answer is recorded at once and delivered seconds later; a dispatch pass in that
    // window read the ask released and promoted the asker before delivery gated it on the named row.
    #[test]
    fn an_answer_naming_reopen_holds_the_asker_and_its_items_until_delivery_ran() {
        let answered = |answer: &str, delivery: &str| {
            ask("answered", Some(answer), Some("reopen|skip")).replace(
                "---\nbody",
                &format!("option_notes: reopen ar-1 first|go on\ndelivery: {delivery}\n---\nbody"),
            )
        };
        for (n, delivery) in ["queued", "delivering"].iter().enumerate() {
            let s = root_with(
                &format!("ask-reopen-{n}"),
                &answered("reopen ar-1", delivery),
            );
            // the asker row's #ask/X1 gate and its held item's ask:X1=reopen tag
            assert_eq!(why(&s, "X1"), REOPENING, "delivery {delivery}");
            assert_eq!(why(&s, "X1=reopen"), REOPENING);
            assert!(!dead(REOPENING));
            // the picked option's note names the row
            let s = root_with(
                &format!("ask-reopen-note-{n}"),
                &answered("reopen", delivery),
            );
            assert_eq!(why(&s, "X1"), REOPENING);
        }
        // Once delivery ran, the #after/<row> gates hold the asker and the ask releases as before.
        for (n, delivery) in ["done", "failed"].iter().enumerate() {
            let s = root_with(
                &format!("ask-reopen-ran-{n}"),
                &answered("reopen ar-1", delivery),
            );
            assert_eq!(why(&s, "X1"), "");
        }
        // An answer that does not lead with reopen releases at once, delivery queued or not.
        let s = root_with("ask-reopen-skip", &answered("skip", "queued"));
        assert_eq!(why(&s, "X1"), "");
        let s = root_with(
            "ask-reopen-prose",
            &answered("skip, do not reopen ar-1", "queued"),
        );
        assert_eq!(why(&s, "X1"), "");
    }

    #[test]
    fn an_item_held_on_a_routed_ask_names_the_sheet_row_it_waits_on() {
        // The case of ar-10523: ask SI3C4D was routed (cancelled, routed_row: SI3C4D) and
        // inbox-triage retitled its row to ar-8847, keeping the ask only on the row's was: line.
        let s = Scratch::new("ask-routed-row");
        let ask = "---\nid: SI3C4D\nstatus: cancelled\nrouted_row: SI3C4D\nclosed_reason: routed at sweep: an action, not a decision: sheet row (in the outbox for the agent-runtime sheet), hold human-SI3C4D\n---\n";
        write(&s.0.join("dotfiles/SI3C4D.md"), ask);
        let sheet =
            s.0.join("notes/lab/projects/current/agent-runtime/README.md");
        let row = |mark: &str| {
            format!("- [{mark}] run(deploy): run the deploy-key script for bnb-game-servers #high <!-- id:ar-8847 filed:2026-12-10 carried:1 -->\n  was: #from/ar-8575-p2 run(dotfiles): Will you run the deploy-key script? (agent-ask SI3C4D; close this row when done) #high #why/blocks-work\n")
        };
        write(&sheet, &row(" "));
        let held = why(&s, "SI3C4D");
        assert_eq!(held, format!("{ROUTED} ar-8847"));
        assert!(is_routed(&held) && !dead(&held));
        // Closed, the row names nothing: the close answers the ask done, which releases the item.
        write(&sheet, &row("x"));
        assert_eq!(why(&s, "SI3C4D"), ROUTED);
        // Cancelled after it was routed, the ask stands for nothing: dead, never repointed.
        write(&sheet, &row(" "));
        write(
            &s.0.join("dotfiles/SI3C4D.md"),
            &ask.replace(
                "routed_row: SI3C4D\n",
                "routed_row: SI3C4D\nrouted_cancelled: 2026-12-18T00:00:00Z\n",
            ),
        );
        assert_eq!(why(&s, "SI3C4D"), "cancelled");
        assert!(!is_routed("cancelled") && !is_routed(&format!("{ROUTED}x")));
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
        assert_eq!(why(&s, "X1=stop"), "answered go, not stop");
        assert!(dead(&why(&s, "X1=stop")));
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
    fn a_worded_answer_releases_the_one_option_it_names() {
        let text = |answer| ask("answered", Some(answer), Some("go|stop"));
        let s = root_with("ask-names", &text("please Stop"));
        assert_eq!(why(&s, "X1=stop"), "");
        assert_eq!(why(&s, "X1=go"), "answered please, not go");
        // Two options named pick neither.
        let s = root_with("ask-names2", &text("either go or stop"));
        assert_eq!(why(&s, "X1=stop"), "answered either, not stop");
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
            pending(Some(&s.0.join("nowhere")), &s.0.join("notes"), "X1"),
            "asks unreadable"
        );
        assert_eq!(pending(None, &s.0.join("notes"), "X1"), "asks unreadable");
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

    #[test]
    fn item_asks_reads_the_field_then_each_tag_then_the_merge_ask() {
        let i = fleet_base::json::parse(
            r#"{"ask":"a1","tags":"x ask:b2=yes ask:c3","merge_ask":"d4 1ef8"}"#,
        )
        .unwrap();
        assert_eq!(item_asks(&i), ["a1", "b2", "c3", "d4"]);
    }
}
