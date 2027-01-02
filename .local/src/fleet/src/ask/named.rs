//! An answer that names another board row to reopen: "reopen ucp-4641", in the answer or in the
//! note of the option it picks. Delivery reopens that row and holds the asking row on it, so the
//! asker's work is never started again in the named row's place; until delivery has run, the
//! queue's ask check (queue/asks.rs `pending`) holds the asker and its items on the answered ask, so
//! no dispatch pass promotes them before the `#after/<row>` gates are on (ar-10567). Why (ar-10562): ask stgtVE's option
//! note said "reopen ucp-4641 so an agent does P1"; the answer "reopen" cleared the asking row
//! ucp-4642's `#ask/` gate, dispatch promoted ucp-4642 again, and ucp-4641 stayed dropped.

use super::board::task_row;
use super::deliver::answer_row;
use super::due::{project_codes, rows_named};
use super::route::board_of;
use super::sys::{self, Env};
use crate::child::{self, Opt};
use agent_core::asks::{leads_with_reopen, Ask};

/// Every row `text` names right after a leading "reopen" (`rows_named`'s ids for the tracker
/// `codes`, joined by commas or "and"), each once, in order, but `own`: reopening the asking row is
/// the plain answer. None when "reopen" does not lead (agent-core `leads_with_reopen`): "do not
/// reopen ar-1" and "reopen. ar-1 waits" name nothing to reopen.
fn rows_after_verb(codes: &[String], text: &str, own: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if !leads_with_reopen(text) {
        return out;
    }
    let bare = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
            .to_string()
    };
    // A sentence ends the list.
    let ends = |w: &str| w.ends_with(['.', ';', ':', '!', '?']);
    for word in text.split_whitespace().skip(1) {
        let b = bare(word);
        match rows_named(codes, &b).as_slice() {
            [r] if r != own && !out.contains(r) => out.push(r.clone()),
            [_] => {}
            _ if b.eq_ignore_ascii_case("and") => {}
            _ => break,
        }
        if ends(word) {
            break;
        }
    }
    out
}

/// What an answer that names rows to reopen asks of delivery: the rows, and the asking row (the
/// ask's task, its queue item's row for a slug) that waits on them.
#[derive(Default)]
pub(super) struct Named {
    pub rows: Vec<String>,
    own: Option<String>,
}

/// The board rows an answer tells delivery to reopen: those named after a leading "reopen" in the
/// answer or in the note of the option it picks, not the asking row. None, at no cost, when neither
/// says "reopen".
pub(super) fn rows_to_reopen(env: &Env, ask: &Ask, answer: &str) -> Named {
    let note = ask.picked_note(answer);
    if !leads_with_reopen(answer) && !leads_with_reopen(note) {
        return Named::default();
    }
    let codes = project_codes();
    let task = ask.get("task");
    let own = task_row(env, &codes, task);
    let skip = own.as_deref().unwrap_or(task);
    let mut rows = rows_after_verb(&codes, answer, skip);
    for r in rows_after_verb(&codes, note, skip) {
        if !rows.contains(&r) {
            rows.push(r);
        }
    }
    Named { rows, own }
}

/// The notes board `row` lives on: its code's project's board (project-map `of_code`, then
/// `board`, else that project), else the ask's own board for a code the map lacks.
pub(super) fn board_of_row(ask: &Ask, row: &str) -> String {
    let code = row.rsplit_once('-').map_or("", |(c, _)| c);
    project_map::cached()
        .and_then(|r| {
            let p = r.of_code(code)?;
            Some(r.board(p).unwrap_or_else(|| p.to_string()))
        })
        .unwrap_or_else(|| board_of(ask))
}

/// `notes [--profile p] ptask <row's board> --owner agent <more...> <row>`.
fn ptask(ask: &Ask, more: &[&str], row: &str) -> child::Ran {
    let board = board_of_row(ask, row);
    let mut w = vec!["notes"];
    let profile = ask.get("profile");
    if !profile.is_empty() {
        w.extend(["--profile", profile]);
    }
    w.extend(["ptask", board.as_str(), "--owner", "agent"]);
    w.extend_from_slice(more);
    w.push(row);
    quiet_run(&w)
}

/// Run `w`, its output and stderr captured, printing nothing.
fn quiet_run(w: &[&str]) -> child::Ran {
    child::run(
        w,
        &Opt {
            quiet: true,
            capture_err: true,
            ..Opt::default()
        },
    )
}

/// The last line a failed child printed, stderr first.
fn why_not(r: &child::Ran) -> String {
    format!("{}\n{}", r.out, r.err)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map_or_else(|| format!("exit {}", r.code), |l| l.trim().to_string())
}

/// What reopening the named rows did: where the answer went, and what failed.
#[derive(Default)]
pub(super) struct Reopened {
    pub went: Vec<String>,
    pub note: Vec<String>,
}

/// Reopen each named row on its board, holding the asking row on them and returning the items the
/// answer would have released (`held`) behind them: reopen_each, gate_asker, return_held.
pub(super) fn reopen_rows(
    env: &Env,
    ask: &Ask,
    answer: &str,
    by: &str,
    named: &Named,
    held: &[String],
) -> Reopened {
    let mut r = Reopened::default();
    let open = reopen_each(ask, answer, by, &named.rows, &mut r);
    if let Some(own) = &named.own {
        gate_asker(ask, own, &named.rows, &mut r);
    }
    return_held(env, ask, answer, held, &open, &mut r);
    r
}

/// Reopen each row, or file a row saying it could not: the rows reopened.
fn reopen_each<'a>(
    ask: &Ask,
    answer: &str,
    by: &str,
    rows: &'a [String],
    r: &mut Reopened,
) -> Vec<&'a str> {
    let why = format!("ask {} answered {}", ask.get("id"), first_words(answer));
    let mut open = Vec::new();
    for row in rows {
        let ran = ptask(ask, &["reopen", "--why", &why], row);
        if ran.ok() {
            r.went.push(format!("reopened {row}"));
            open.push(row.as_str());
            continue;
        }
        let cannot = format!("could not reopen {row}: {}", why_not(&ran));
        match answer_row(ask, answer, by, &cannot) {
            Ok(()) => r.went.push(format!("a board row says it {cannot}")),
            Err(e) => r.note.push(format!("{cannot}, and {e}")),
        }
    }
    open
}

/// Tag the asking row `own` `#after/<row>` for each row: pending while the row is open, dead when
/// it could not be reopened, so dispatch promotes the asker in neither case.
fn gate_asker(ask: &Ask, own: &str, rows: &[String], r: &mut Reopened) {
    for row in rows {
        let tag = format!("after/{row}");
        let ran = ptask(ask, &["tag", "--add", &tag], own);
        if ran.ok() {
            r.went.push(format!("{own} waits on #{tag}"));
        } else {
            r.note
                .push(format!("{own} was not gated #{tag}: {}", why_not(&ran)));
        }
    }
}

/// Return each held queue item to its row (`<queue> return`), gated on the rows reopened, so it
/// starts after them and not now.
fn return_held(
    env: &Env,
    ask: &Ask,
    answer: &str,
    held: &[String],
    open: &[&str],
    r: &mut Reopened,
) {
    let back = format!(
        "ask {} answered {}, which reopened another row",
        ask.get("id"),
        first_words(answer)
    );
    let gates: Vec<String> = open.iter().map(|o| format!("after/{o}")).collect();
    for slug in held {
        let mut more = vec!["return", slug.as_str(), "--class", "wait", "--why", &back];
        for g in &gates {
            more.extend(["--gate", g.as_str()]);
        }
        let ran = quiet_run(&sys::with(env.ctx.s("AGENT_ASK_QUEUE_CMD"), &more));
        if ran.ok() {
            r.went.push(format!("returned {slug} to its row"));
        } else {
            r.note
                .push(format!("{slug} was not returned: {}", why_not(&ran)));
        }
    }
}

/// The answer's first 80 characters, one line, for a `--why`.
fn first_words(answer: &str) -> String {
    let one: String = answer.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("\"{}\"", one.chars().take(80).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes() -> Vec<String> {
        vec!["ucp".into(), "ar".into()]
    }

    #[test]
    fn the_rows_after_a_leading_reopen_are_named_not_the_asker_nor_rows_elsewhere() {
        let rows = |t: &str| rows_after_verb(&codes(), t, "ucp-4642");
        assert_eq!(
            rows("reopen ucp-4641 so an agent does P1 before ucp-4643"),
            ["ucp-4641"]
        );
        assert_eq!(
            rows("Reopen ucp-4641, ucp-4640 and ar-7."),
            ["ucp-4641", "ucp-4640", "ar-7"]
        );
        assert_eq!(rows("reopen ucp-4642"), Vec::<String>::new());
        assert_eq!(rows("reopen it, then do ucp-4641"), Vec::<String>::new());
        assert_eq!(rows("ship ucp-4641"), Vec::<String>::new());
        assert_eq!(rows("reopen. ucp-4641 waits"), Vec::<String>::new());
        assert_eq!(rows("reopen zz-1"), Vec::<String>::new());
        // Only a leading "reopen" asks for it: prose that mentions one is no instruction.
        assert_eq!(rows("do not reopen ucp-4641"), Vec::<String>::new());
        assert_eq!(rows("never reopen ucp-4641, skip it"), Vec::<String>::new());
        assert_eq!(rows("skip; reopen ucp-4641 later"), Vec::<String>::new());
    }

    #[test]
    fn a_row_is_reached_on_its_own_board_under_the_asks_profile_when_it_has_one() {
        use fleet_base::test_util::calls::Script;
        let sh = Script::new();
        sh.ok("notes", "");
        for body in ["project: demo\n", "project: demo\nprofile: work\n"] {
            assert!(ptask(&Ask::parse(body), &["reopen"], "zzq-1").ok());
        }
        let log = sh.log();
        assert!(log[0].starts_with("notes ptask "), "{log:?}");
        assert!(log[1].starts_with("notes --profile work ptask "), "{log:?}");
        assert!(log[1].ends_with(" --owner agent reopen zzq-1"), "{log:?}");
    }
}
