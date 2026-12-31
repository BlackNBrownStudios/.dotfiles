//! The asks a closed row answers: a routed ask once its sheet row closes, and a pending ask whose
//! option waits on a board row once that row is ticked done (`waits_row:`, ar-12069). The due pass
//! (`assume-due`) runs it on every pass.

use super::answer;
use super::due::all_files;
use super::sys::Env;
use agent_core::asks::Scope;
use std::path::Path;

/// Answer each ask whose row is closed, as the close does, delivered so its resume runs: a routed
/// ask `done` once its sheet row closes, and a pending ask waiting on a board row (`waits_row:`)
/// its waiting option once that row closes (ar-12069). One cancelled after it was routed is left,
/// as `answer::released` refuses it.
pub fn settle_released(env: &Env) {
    settle_released_at(env, &agent_core::sheet_rows::notes_dir());
}

/// `settle_released`, reading the sheets under `notes`.
pub(super) fn settle_released_at(env: &Env, notes: &Path) {
    for (_, a) in all_files(env, Scope::All) {
        let routed = a.routed() && a.get("routed_cancelled").is_empty();
        if !routed && a.row_wait().is_none() {
            continue;
        }
        let id = a.get("id");
        if answer::released_at(env, id, notes).is_ok() {
            let (opt, why) = a.row_wait().map_or_else(
                || {
                    (
                        "done",
                        format!("its sheet row of ask {} is closed", a.get("routed_row")),
                    )
                },
                |(row, opt)| (opt, format!("board row {row} is done")),
            );
            eprintln!("agent-ask: {id} answered {opt}: {why}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F465ZV's shape (ar-12069): an ask whose option waits on board row ar-8847 is answered that
    /// option, once, by the due pass after the row is ticked done; never while it stands, when it
    /// was dropped or the sheets are unreadable, and never over the human's own answer.
    #[test]
    fn closing_the_row_an_ask_waits_on_answers_its_waiting_option_once() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("row-wait-settle");
        let notes = s.0.join("notes");
        let sheet = notes.join("lab/projects/current/agent-runtime/README.md");
        let row = |mark: &str| {
            format!("- [{mark}] run(deploy): run the deploy-key script #owner/human <!-- id:ar-8847{} -->\n", if mark == "x" { " done:2026-12-22" } else { "" })
        };
        write(&sheet, &row(" "));
        let ask = |id: &str, status: &str| {
            write(
                &s.0.join(format!("asks/demo/{id}.md")),
                &format!("id: {id}\nproject: demo\nstatus: {status}\nquestion: Land #67 once you add its deploy key, or close it?\noptions: land|close\noption_notes: land #67 after you run the deploy-key script (row ar-8847)|close #67\nanswer: {}\nanswered_at:\nanswered_by:\nwaits_row: ar-8847\nwaits_option: land\n", if status == "pending" { "" } else { "close" }),
            );
        };
        ask("F4", "pending");
        ask("H1", "answered");
        let env = Env::for_test(s.0.join("asks"), &[]);
        let read = |id: &str| env.ask(&s.0.join(format!("asks/demo/{id}.md")));
        // The row stands: nothing is answered.
        settle_released_at(&env, &notes);
        assert_eq!(read("F4").get("status"), "pending");
        // A row dropped, or sheets that cannot be read, are no proof the step was done.
        write(&sheet, "- [x] run(deploy): run the deploy-key script <!-- id:ar-8847 dropped: not needed -->\n");
        settle_released_at(&env, &notes);
        assert_eq!(read("F4").get("status"), "pending");
        write(&sheet, &row("x"));
        settle_released_at(&env, &s.0.join("gone"));
        assert_eq!(read("F4").get("status"), "pending");
        // The row closed: answered land by hold, its delivery queued.
        settle_released_at(&env, &notes);
        let a = read("F4");
        assert_eq!(
            [
                a.get("status"),
                a.get("answer"),
                a.get("answered_by"),
                a.get("delivery")
            ],
            ["answered", "land", "hold", "queued"]
        );
        assert_eq!(
            a.get("answer_note"),
            "row ar-8847 is closed, so land goes ahead"
        );
        // A second pass answers nothing more, and the human's own answer stands.
        let at = a.get("answered_at").to_string();
        settle_released_at(&env, &notes);
        assert_eq!(read("F4").get("answered_at"), at);
        let h = read("H1");
        assert_eq!([h.get("answer"), h.get("answered_by")], ["close", ""]);
    }
}
