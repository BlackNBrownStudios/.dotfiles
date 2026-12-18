//! An answer that names another board row to reopen: "reopen ucp-4641", in the answer or in the
//! note of the option it picks. Delivery reopens that row and holds the asking row on it, so the
//! asker's work is never started again in the named row's place. Why (ar-10562): ask stgtVE's option
//! note said "reopen ucp-4641 so an agent does P1"; the answer "reopen" cleared the asking row
//! ucp-4642's `#ask/` gate, dispatch promoted ucp-4642 again, and ucp-4641 stayed dropped.

use super::board::task_row;
use super::deliver::answer_row;
use super::due::rows_named;
use super::route::board_of;
use super::sys::{self, Env, Opt};
use agent_core::asks::Ask;

/// The word that names rows to reopen; the rows follow it, joined by commas or "and".
const VERB: &str = "reopen";

/// Every row `text` names right after the word "reopen" (`rows_named`'s ids for the tracker
/// `codes`), each once, in order, but `own`: reopening the asking row is the plain answer.
fn rows_after_verb(codes: &[String], text: &str, own: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut after = false;
    for word in text.split_whitespace() {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        if bare.eq_ignore_ascii_case(VERB) {
            after = true;
        } else if after {
            let rows = rows_named(codes, bare);
            if let [r] = rows.as_slice() {
                if r != own && !out.contains(r) {
                    out.push(r.clone());
                }
            } else if !bare.eq_ignore_ascii_case("and") && !bare.is_empty() {
                after = false;
            }
        }
        // A sentence ends the list: "reopen. ucp-4641 waits" names nothing to reopen.
        if word.ends_with(['.', ';', ':', '!', '?']) {
            after = false;
        }
    }
    out
}

/// The board rows an answer tells delivery to reopen: those named after "reopen" in the answer
/// or in the note of the option it picks, not the asking row. None, at no cost, when neither says
/// "reopen".
pub(super) fn rows_to_reopen(ask: &Ask, answer: &str) -> (Vec<String>, Vec<String>) {
    let note = ask.picked_note(answer);
    if !format!("{answer} {note}").to_lowercase().contains(VERB) {
        return (Vec::new(), Vec::new());
    }
    let codes: Vec<String> = sys::bash(&["project-name.sh"], "project_codes", &[], &Opt::quiet())
        .out
        .trim()
        .split('|')
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect();
    let task = ask.get("task");
    let mut rows = rows_after_verb(&codes, answer, task);
    for r in rows_after_verb(&codes, note, task) {
        if !rows.contains(&r) {
            rows.push(r);
        }
    }
    (rows, codes)
}

/// `notes [--profile p] ptask <board> --owner agent <more...>` on the ask's board.
fn ptask<'a>(ask: &'a Ask, board: &'a str, more: &[&'a str]) -> sys::Ran {
    let mut w = vec!["notes"];
    let profile = ask.get("profile");
    if !profile.is_empty() {
        w.extend(["--profile", profile]);
    }
    w.extend(["ptask", board, "--owner", "agent"]);
    w.extend_from_slice(more);
    sys::run(
        &w,
        &Opt {
            quiet: true,
            capture_err: true,
            ..Opt::default()
        },
    )
}

/// The last line a failed child printed, stderr first.
fn why_not(r: &sys::Ran) -> String {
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

/// Reopen each named row on the ask's board, or file a row saying it could not; hold the asking
/// row (the ask's task) with `#after/<row>` for each, which reads pending while the row is open and
/// dead when it could not be reopened, so dispatch promotes the asker in neither case; and return
/// each queue item the answer would have released (`held`) to its row behind the rows reopened.
pub(super) fn reopen_rows(
    env: &Env,
    ask: &Ask,
    answer: &str,
    by: &str,
    rows: &[String],
    codes: &[String],
    held: &[String],
) -> Reopened {
    let mut r = Reopened::default();
    let board = board_of(ask);
    let id = ask.get("id");
    let why = format!("ask {id} answered {}", first_words(answer));
    let mut open = Vec::new();
    for row in rows {
        let ran = ptask(ask, &board, &["reopen", "--why", &why, row]);
        if ran.ok() {
            r.went.push(format!("reopened {row}"));
            open.push(row.as_str());
        } else {
            let cannot = format!("could not reopen {row}: {}", why_not(&ran));
            match answer_row(ask, answer, by, &cannot) {
                Ok(()) => r.went.push(format!("a board row says it {cannot}")),
                Err(e) => r.note.push(format!("{cannot}, and {e}")),
            }
        }
    }
    if let Some(own) = task_row(env, codes, ask.get("task")) {
        for row in rows {
            let tag = format!("after/{row}");
            let ran = ptask(ask, &board, &["tag", "--add", &tag, &own]);
            if ran.ok() {
                r.went.push(format!("{own} waits on #{tag}"));
            } else {
                r.note
                    .push(format!("{own} was not gated #{tag}: {}", why_not(&ran)));
            }
        }
    }
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    for slug in held {
        let back = format!(
            "ask {id} answered {}, which reopened another row",
            first_words(answer)
        );
        let mut more = vec!["return", slug.as_str(), "--why", &back];
        let gates: Vec<String> = open.iter().map(|o| format!("after/{o}")).collect();
        for g in &gates {
            more.extend(["--gate", g.as_str()]);
        }
        let ran = sys::run(
            &sys::with(q, &more),
            &Opt {
                quiet: true,
                capture_err: true,
                ..Opt::default()
            },
        );
        if ran.ok() {
            r.went.push(format!("returned {slug} to its row"));
        } else {
            r.note
                .push(format!("{slug} was not returned: {}", why_not(&ran)));
        }
    }
    r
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
    fn the_rows_after_reopen_are_named_not_the_asker_nor_rows_elsewhere() {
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
    }
}
