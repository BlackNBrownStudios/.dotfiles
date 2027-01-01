//! The asks a closed row answers: a routed ask once its sheet row closes, and a pending ask whose
//! option waits on a board row once that row is ticked done (`waits_row:`, ar-12069). The due pass
//! (`assume-due`) runs it on every pass. A routed ask that carries a `check:` closes its own row
//! first once that check passes, so the human never ticks a row whose step is already done.

use super::due::all_files;
use super::sys::{self, Env};
use super::{answer, check, delay, named};
use crate::child::{self, Opt};
use agent_core::asks::{Ask, Scope};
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
        if routed && delay::has_check(&a) {
            close_on_check(env, &a, notes);
        }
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

/// A routed ask's check went with it onto its sheet row: while that row stands, the due pass runs
/// the check on the ask's host and, once it passes, ticks the row done with the ask as proof, which
/// the release below then answers. Whether it closed the row.
fn close_on_check(env: &Env, a: &Ask, notes: &Path) -> bool {
    let (cmd, host) = (a.get("check"), a.get("host"));
    if host.is_empty() {
        return false;
    }
    let Some(rid) = agent_core::sheet_rows::ask_row_id(notes, a.get("id")) else {
        return false;
    };
    if !check::passes(env, host, cmd) {
        return false;
    }
    let words = close_words(a, &named::board_of_row(a, &rid), &rid);
    let ran = child::run(
        &words.iter().map(String::as_str).collect::<Vec<_>>(),
        &Opt {
            quiet: true,
            capture_err: true,
            ..Opt::default()
        },
    );
    if ran.code != 0 {
        eprintln!(
            "agent-ask: {}: its check passed but row {rid} did not close: {}",
            a.get("id"),
            ran.err.trim()
        );
        return false;
    }
    eprintln!(
        "agent-ask: {}: its check passed, so row {rid} is closed",
        a.get("id")
    );
    true
}

/// The `notes ptask` words that tick a routed ask's row `rid` on `board` done, the ask its proof.
fn close_words(a: &Ask, board: &str, rid: &str) -> Vec<String> {
    let mut w: Vec<String> = vec!["notes".into(), "ptask".into()];
    let profile = a.get("profile");
    if !profile.is_empty() {
        w.extend(["--profile".into(), profile.to_string()]);
    }
    w.extend([
        board.to_string(),
        "done".into(),
        "--proof".into(),
        format!("agent-ask:{} check passed", a.get("id")),
        rid.to_string(),
    ]);
    w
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

    /// A routed ask's check closes its row only once it passes, on its host, while the row stands
    /// (plan pelsae P6, ar-13071): F0D9nt's shape, whose check was never run after routing.
    #[test]
    fn a_routed_asks_check_closes_its_row_only_when_it_passes() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("routed-check-close");
        let notes = s.0.join("notes");
        let sheet = notes.join("lab/projects/current/agent-runtime/README.md");
        write(&sheet, "- [ ] run(dotfiles): merge 8013 (agent-ask F0D9nt; close this row when done) #high #owner/human <!-- id:ar-9 -->\n");
        let file = s.0.join("asks/dotfiles/F0D9nt.md");
        let ask = |host: &str| {
            write(
                &file,
                &format!("id: F0D9nt\nproject: dotfiles\nprofile: home\nstatus: cancelled\nrouted_row: ar-9\nquestion: Merge 8013?\ncheck: false\nhost: {host}\n"),
            );
        };
        let env = Env::for_test(s.0.join("asks"), &[]);
        // No host, or a row that is gone: the check never runs.
        ask("");
        assert!(!close_on_check(&env, &env.ask(&file), &notes));
        ask("here");
        assert!(!close_on_check(&env, &env.ask(&file), &s.0.join("gone")));
        // A check that fails leaves the row and the ask as they are.
        assert!(!close_on_check(&env, &env.ask(&file), &notes));
        assert!(std::fs::read_to_string(&sheet)
            .unwrap()
            .starts_with("- [ ]"));
        // The words that close it name the profile, the board, the ask as proof and the row.
        assert_eq!(
            close_words(&env.ask(&file), "agent-runtime", "ar-9"),
            [
                "notes",
                "ptask",
                "--profile",
                "home",
                "agent-runtime",
                "done",
                "--proof",
                "agent-ask:F0D9nt check passed",
                "ar-9"
            ]
        );
    }
}
