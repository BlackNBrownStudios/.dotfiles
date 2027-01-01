//! Which rows of the human's sheets are still open: the one reader of the lab sheets
//! (`<notes>/lab/**/README.md`), the work profiles' sheets (`<notes>/employment/**/README.md`) and
//! the outbox (`<notes>/outbox.md`, where a row waits for inbox-triage). agent-ask asks it whether
//! the row an action ask filed is still open (its answer is the row's close). Only those files: a doc quoting a row is no record
//! of it.

use std::path::Path;

/// What `find` returns for the first line, of an open row (not ticked `[x]`) of a lab sheet or the
/// outbox, its own or its indented `was:` line, that it answers `Some` for; `find` gets the row's own
/// line, then the line it is asked about (the same line for the row's own). A row is `- [c]` then a space or the line's end.
/// The `was:` line carries the open mark of the row above: inbox-triage retitles a row and keeps the
/// original there. A blank, whitespace-only or unindented line ends the row; other detail lines
/// keep it. A file that cannot be read has no open row: a caller that must not read a closed row from
/// a failure checks `sheets_readable` first.
pub fn find_open_row<T>(notes: &Path, find: &dyn Fn(&str, &str) -> Option<T>) -> Option<T> {
    let open_row = |text: &str| {
        let mut open = false;
        let mut head = "";
        text.lines().find_map(|l| {
            let t = l.trim_start();
            let mark = t.strip_prefix("- [").and_then(|r| {
                let mut c = r.chars();
                let m = c.next()?;
                (c.next()? == ']' && matches!(c.next(), None | Some(' '))).then_some(m)
            });
            if let Some(m) = mark {
                open = !matches!(m, 'x' | 'X');
                head = t;
                return if open { find(t, t) } else { None };
            }
            if t.is_empty() || t.len() == l.len() {
                open = false;
                return None;
            }
            if open && t.starts_with("was: ") {
                find(head, t)
            } else {
                None
            }
        })
    };
    let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| open_row(&t));
    walk_sheets(notes, &|name| name == "README.md", &read)
}

/// The first `Some` `read` gives for the outbox, then each file under `<notes>/lab` and
/// `<notes>/employment` whose name `keep` takes.
fn walk_sheets<T>(
    notes: &Path,
    keep: &dyn Fn(&str) -> bool,
    read: &dyn Fn(&Path) -> Option<T>,
) -> Option<T> {
    if let Some(hit) = read(&notes.join("outbox.md")) {
        return Some(hit);
    }
    let mut stack = vec![notes.join("lab"), notes.join("employment")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if keep(&e.file_name().to_string_lossy()) {
                if let Some(hit) = read(&p) {
                    return Some(hit);
                }
            }
        }
    }
    None
}

/// `find_open_row` for a test that needs no value: true while some open row line satisfies `has`.
pub fn open_row_has(notes: &Path, has: &dyn Fn(&str) -> bool) -> bool {
    find_open_row(notes, &|_, t| has(t).then_some(())).is_some()
}

/// The sheets' directory reads, so a row not found is a row closed or gone, never one unread.
pub fn sheets_readable(notes: &Path) -> bool {
    std::fs::read_dir(notes.join("lab")).is_ok()
}

/// The notes directory of this process's environment: `$HOME/.notes`.
pub fn notes_dir() -> std::path::PathBuf {
    crate::session::home().join(".notes")
}

/// True while the open row of the action ask `id` is on a sheet: a row whose text holds
/// `(agent-ask <id>;`, which agent-ask's `route_physical` writes.
pub fn ask_row_open(notes: &Path, id: &str) -> bool {
    let needle = format!("(agent-ask {id};");
    open_row_has(notes, &|t| t.contains(&needle))
}

/// True while the board row `id` (its `id:<code>-<n>` marker) is open on a sheet: what post reads
/// before an ask may wait on that row (`waits_row:`).
pub fn board_row_open(notes: &Path, id: &str) -> bool {
    find_open_row(notes, &|head, t| {
        (head == t && row_id(head).as_deref() == Some(id)).then_some(())
    })
    .is_some()
}

/// True when the board row `id` is found ticked done: `[x]` with a `done:` marker and no `dropped:`
/// or `dup:` one, on any sheet or its version files (`<notes>/lab/**/*.md`, `employment/**`, the
/// outbox). A row dropped, deduplicated, edited or gone is no proof its step was done, so an ask
/// waiting on it is left to the human.
pub fn board_row_done(notes: &Path, id: &str) -> bool {
    let done = |l: &str| {
        let t = l.trim_start();
        (t.starts_with("- [x]") || t.starts_with("- [X]"))
            && row_id(t).as_deref() == Some(id)
            && marker_token(t, "done:").is_some()
            && marker_token(t, "dropped:").is_none()
            && marker_token(t, "dup:").is_none()
    };
    let read = |p: &Path| {
        std::fs::read_to_string(p)
            .is_ok_and(|t| t.lines().any(done))
            .then_some(())
    };
    walk_sheets(notes, &|name| name.ends_with(".md"), &read).is_some()
}

/// The lead of the agent board row agent-ask's delivery files for an answer nobody is left to act on.
pub const ANSWER_ROW_LEAD: &str = "chore(ask): ";

/// How that row names its ask, after its text.
pub fn answer_row_tag(id: &str) -> String {
    format!("(ask {id})")
}

/// True while an open row the answer of ask `id` filed is on a sheet. Both the lead and the tag, since
/// a row about an ask quotes `(ask <id>)` too.
pub fn answer_row_open(notes: &Path, id: &str) -> bool {
    let tag = answer_row_tag(id);
    open_row_has(notes, &|t| t.contains(ANSWER_ROW_LEAD) && t.contains(&tag))
}

/// True while an open row carries a gate on ask `id` that this answer clears: bare `#ask/<id>`, or
/// `#ask/<id>/<opt>[/<opt>...]` with `pick` (the answer's first word, lowercased) among the options.
/// Ids and options compare case-insensitively. Such a row starts from the answer, so it needs no row
/// of its own; a gate naming other options never starts, so its answer is still filed. Like every
/// sheet read here it covers the outbox and the work profiles' sheets.
pub fn ask_gate_open(notes: &Path, id: &str, pick: &str) -> bool {
    let gate = format!("#ask/{}", id.to_lowercase());
    let id_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    find_open_row(notes, &|head, _| {
        let low = head.to_lowercase();
        low.match_indices(&gate)
            .any(|(i, _)| {
                let before = low[..i].chars().next_back();
                let rest = &low[i + gate.len()..];
                if before.is_some_and(|c| id_char(c) || c == '/') {
                    return false;
                }
                match rest.chars().next() {
                    None => true,
                    Some('/') => rest[1..]
                        .split(|c: char| !(id_char(c) || c == '/'))
                        .next()
                        .unwrap_or("")
                        .split('/')
                        .any(|o| o == pick),
                    Some(c) => !id_char(c),
                }
            })
            .then_some(())
    })
    .is_some()
}

/// The board id of the open row `ask_row_open` finds for the ask `id`: what an item held on that
/// ask waits on, by the id the human sees. A row inbox-triage retitled keeps the ask only on its
/// `was:` line, so the id is the row's own. None for no open row, or one with no id yet.
pub fn ask_row_id(notes: &Path, id: &str) -> Option<String> {
    let needle = format!("(agent-ask {id};");
    find_open_row(notes, &|head, t| {
        t.contains(&needle).then(|| row_id(head)).flatten()
    })
}

/// A row's id, the `id:<code>-<n>` token in its marker comment (notes-cli docs/board.md, "The task row"), e.g.
/// `ar-142`. None when the row has no id yet.
pub fn row_id(line: &str) -> Option<String> {
    marker_token(line, "id:")
        .filter(|id| is_row_id(id))
        .map(str::to_string)
}

/// The id of the row a notes answer prints (an add's row, a refusal's `already open on <file>: <row>`):
/// the first line with a [`row_id`].
pub fn printed_id(out: &str) -> Option<String> {
    out.lines().find_map(row_id)
}

/// The value of the first `<key>value` token in a row's trailing marker (`key` ends in `:`).
pub fn marker_token<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let t = line.trim_end().strip_suffix("-->")?;
    t[t.rfind("<!--")? + 4..]
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix(key))
}

/// [`marker_token`] past a bare key: `<!-- id: by:me id:ar-5 -->` reads `ar-5` for `id:`.
pub fn marker_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let t = line.trim_end().strip_suffix("-->")?;
    t[t.rfind("<!--")? + 4..]
        .split_whitespace()
        .filter_map(|tok| tok.strip_prefix(key))
        .find(|v| !v.is_empty())
}

/// True when `s` is shaped like a row id: 2-4 lowercase letters, a hyphen, a number.
pub fn is_row_id(s: &str) -> bool {
    let Some((code, n)) = s.split_once('-') else {
        return false;
    };
    (2..=4).contains(&code.len())
        && code.bytes().all(|b| b.is_ascii_lowercase())
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// The id `<lead><id>;` names on one line: `lead` is the row's words up to and with `(agent-ask `,
/// and the id is what runs to the `;`. None when the line has no such lead or the id is no id.
pub fn ask_named(line: &str, lead: &str) -> Option<String> {
    let rest = line.split_once(lead)?.1;
    let id = rest.split_once(';')?.0;
    (!id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then(|| id.to_string())
}

/// The ask an open row names after `lead` (`ask_named`): the first open row found, for the join of a repost of the same action.
pub fn open_row_ask(notes: &Path, lead: &str) -> Option<String> {
    find_open_row(notes, &|_, t| ask_named(t, lead))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> std::path::PathBuf {
        let n = std::env::temp_dir().join(format!("sheet-rows-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&n);
        std::fs::create_dir_all(n.join("lab/projects/current/demo")).unwrap();
        n
    }

    #[test]
    fn a_board_row_is_open_by_its_own_id_and_done_only_when_ticked_done() {
        let n = tree("board-row");
        let sheet = n.join("lab/projects/current/demo/README.md");
        let row = |mark: &str, tail: &str| {
            format!("- [{mark}] run(deploy): add the key #owner/human <!-- id:ar-8847 filed:2026-12-10{tail} -->\n  was: see ar-9 <!-- id:ar-9 -->\n")
        };
        std::fs::write(&sheet, row(" ", "")).unwrap();
        assert!(board_row_open(&n, "ar-8847"));
        assert!(!board_row_done(&n, "ar-8847"));
        // Negative controls: a prefix is not the id, a was: line's marker is no row of its own.
        assert!(!board_row_open(&n, "ar-884"));
        assert!(!board_row_open(&n, "ar-9"));
        // Done, moved to a version file as the close leaves it.
        std::fs::write(&sheet, "").unwrap();
        let ver = n.join("lab/projects/current/demo/versions/v0.6.0.md");
        std::fs::create_dir_all(ver.parent().unwrap()).unwrap();
        std::fs::write(&ver, row("x", " done:2026-12-22 the human ran it")).unwrap();
        assert!(!board_row_open(&n, "ar-8847"));
        assert!(board_row_done(&n, "ar-8847"));
        assert!(!board_row_done(&n, "ar-884"));
        // A drop, a dup, a tick with no done: and a row gone are no proof.
        for tail in [" dropped: not needed", " dup:ar-1 done:2026-12-22", ""] {
            std::fs::write(&ver, row("x", tail)).unwrap();
            assert!(!board_row_done(&n, "ar-8847"), "{tail}");
        }
        std::fs::remove_file(&ver).unwrap();
        assert!(!board_row_done(&n, "ar-8847"));
    }

    #[test]
    fn a_row_id_is_two_to_four_letters_a_dash_and_digits() {
        assert!(is_row_id("ar-12"));
        assert!(is_row_id("game-1"));
        // NEGATIVE CONTROL: a title, a long prefix, no digits
        assert!(!is_row_id("fix crash"));
        assert!(!is_row_id("games-1"));
        assert!(!is_row_id("ar-"));
        assert!(!is_row_id("Ar-1"));
    }

    #[test]
    fn a_printed_id_is_the_first_rows_that_has_one() {
        let of = |out: &str| printed_id(out);
        assert_eq!(
            of("added\n- [ ] x <!-- by:me id:ar-5 -->\n<!-- id:ar-6 -->").as_deref(),
            Some("ar-5")
        );
        assert_eq!(
            of("already open on /x/README.md: - [ ] y <!-- id:hc-1 a:b -->").as_deref(),
            Some("hc-1")
        );
        // NEGATIVE CONTROL: a token that only opens like a row id, or an id outside the marker
        assert_eq!(of("x <!-- id:ar-7z -->\nid:ar-8\n<!-- id:AR-1 -->"), None);
    }

    #[test]
    fn a_marker_value_skips_a_bare_key_and_a_marker_token_keeps_it() {
        fn v(l: &str) -> Option<&str> {
            marker_value(l, "id:")
        }
        assert_eq!(v("- [ ] x <!-- id: by:me id:ar-5 -->"), Some("ar-5"));
        assert_eq!(v("- [ ] x <!-- by:me id:ab-3 at:now -->"), Some("ab-3"));
        assert_eq!(
            marker_token("- [ ] x <!-- dropped: -->", "dropped:"),
            Some("")
        );
        // NEGATIVE CONTROL: a bare key, or no marker at the end, reads nothing
        assert_eq!(v("- [ ] x <!-- id: -->"), None);
        assert_eq!(v("- [ ] x id:ar-5"), None);
    }

    #[test]
    fn an_action_ask_stands_while_its_row_is_open() {
        let n = tree("stands");
        let sheet = n.join("lab/projects/current/demo/README.md");
        let row = |mark: &str, id: &str| {
            format!("- [{mark}] run(demo): plug in the drive? (agent-ask {id}; close this row when done) #high <!-- id:dm-1 -->\n")
        };
        std::fs::write(&sheet, row(" ", "Ab12")).unwrap();
        assert!(ask_row_open(&n, "Ab12"));
        assert_eq!(
            open_row_ask(&n, "run(demo): plug in the drive? (agent-ask ").as_deref(),
            Some("Ab12")
        );
        std::fs::write(&sheet, row("/", "Ab12")).unwrap();
        assert!(ask_row_open(&n, "Ab12"));
        // Negative controls: a ticked row is closed, a longer id is not this one, another question
        // is not a twin, and a doc quoting the open row is no record of it.
        std::fs::write(&sheet, row("x", "Ab12")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        assert_eq!(
            open_row_ask(&n, "run(demo): plug in the drive? (agent-ask "),
            None
        );
        std::fs::write(&sheet, row(" ", "Ab123")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        assert_eq!(
            open_row_ask(&n, "run(demo): plug in the cable? (agent-ask "),
            None
        );
        assert_eq!(
            open_row_ask(&n, "run(other): plug in the drive? (agent-ask "),
            None
        );
        std::fs::write(&sheet, "").unwrap();
        std::fs::write(sheet.with_file_name("improvements.md"), row(" ", "Ab12")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        // A row still in the outbox is open.
        std::fs::write(n.join("outbox.md"), row(" ", "Ab12")).unwrap();
        assert!(ask_row_open(&n, "Ab12"));
        std::fs::remove_dir_all(&n).unwrap();
    }

    #[test]
    fn an_answers_row_is_open_by_its_own_text_or_its_was_line_never_by_a_row_that_quotes_the_ask() {
        let n = tree("answer");
        let sheet = n.join("lab/projects/current/demo/README.md");
        let filed = "chore(ask): fix the check? -> answered: fix (ask Ab12) #size/s";
        std::fs::write(&sheet, format!("- [ ] {filed}\n")).unwrap();
        assert!(answer_row_open(&n, "Ab12"));
        assert!(!answer_row_open(&n, "Ab1"));
        let retitled = |mark: &str| {
            format!("- [{mark}] fix(ci): the check <!-- id:dm-1 -->\n  was: #agent {filed}\n")
        };
        std::fs::write(&sheet, retitled("/")).unwrap();
        assert!(answer_row_open(&n, "Ab12"));
        std::fs::write(&sheet, retitled("x")).unwrap();
        assert!(!answer_row_open(&n, "Ab12"));
        std::fs::write(&sheet, "- [ ] fix(ask): it was asked twice (ask Ab12)\n").unwrap();
        assert!(!answer_row_open(&n, "Ab12"));
        std::fs::remove_dir_all(&n).unwrap();
    }

    #[test]
    fn a_row_gated_on_an_ask_is_open_by_a_gate_this_answer_clears() {
        let n = tree("gate");
        let sheet = n.join("lab/projects/current/demo/README.md");
        let row = |mark: &str, tag: &str| {
            format!("- [{mark}] fix(x): retry landing {tag} #size/s <!-- id:dm-1 -->\n")
        };
        let open = |mark: &str, tag: &str, pick: &str| {
            std::fs::write(&sheet, row(mark, tag)).unwrap();
            ask_gate_open(&n, "Ab12", pick)
        };
        assert!(open(" ", "#ask/Ab12", "no"));
        assert!(open(" ", "#ask/ab12", "no"));
        assert!(open(" ", "(#ask/Ab12),", "no"));
        assert!(open(" ", "#ask/Ab12/yes/fix", "fix"));
        // Negative controls: another option, a ticked row, a longer id, a quote, a mid-token tag.
        assert!(!open(" ", "#ask/Ab12/yes", "no"));
        assert!(!open(" ", "#ask/Ab12/left", "no"));
        assert!(!open("x", "#ask/Ab12", "no"));
        assert!(!open(" ", "#ask/Ab123", "no"));
        assert!(!open(" ", "(ask Ab12)", "no"));
        assert!(!open(" ", "x#ask/Ab12", "no"));
        std::fs::remove_dir_all(&n).unwrap();
    }

    #[test]
    fn a_retitled_row_is_open_by_its_was_line_under_the_rows_own_mark() {
        let n = tree("was");
        let sheet = n.join("lab/projects/current/demo/README.md");
        let retitled = |mark: &str, gap: &str| {
            format!("- [{mark}] run(demo): plug in the drive <!-- id:dm-1 -->\n{gap}  was: run(demo): plug in the drive? (agent-ask Ab12; close this row when done) #high\n")
        };
        std::fs::write(&sheet, retitled(" ", "")).unwrap();
        assert!(ask_row_open(&n, "Ab12"));
        std::fs::write(&sheet, retitled("x", "")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        std::fs::write(&sheet, retitled(" ", "\n")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        std::fs::write(&sheet, retitled(" ", "  \n")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        // An indented line that is no `was:` line is no record; a bare `- [ ]` is a row, `- [ ]x` not.
        let under = |row: &str, detail: &str| {
            format!("{row}\n  {detail} (agent-ask Ab12; close this row when done)\n")
        };
        std::fs::write(&sheet, under("- [ ] other row", "note:")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        std::fs::write(&sheet, under("- [ ]", "was:")).unwrap();
        assert!(ask_row_open(&n, "Ab12"));
        std::fs::write(&sheet, under("- [ ]x", "was:")).unwrap();
        assert!(!ask_row_open(&n, "Ab12"));
        std::fs::remove_dir_all(&n).unwrap();
    }

    #[test]
    fn an_ask_row_id_is_the_open_rows_own_id_found_by_its_line_or_its_was_line() {
        let n = tree("rowid");
        let sheet = n.join("lab/projects/current/demo/README.md");
        let retitled = |mark: &str| {
            format!("- [{mark}] run(deploy): run the deploy-key script #high <!-- id:ar-8847 filed:2026-12-10 carried:1 -->\n  was: run(dotfiles): Will you run the deploy-key script? (agent-ask SI3C4D; close this row when done) #high\n")
        };
        std::fs::write(&sheet, retitled(" ")).unwrap();
        assert_eq!(ask_row_id(&n, "SI3C4D").as_deref(), Some("ar-8847"));
        std::fs::write(&sheet, retitled("x")).unwrap();
        assert_eq!(ask_row_id(&n, "SI3C4D"), None);
        // A row that carries the ask on its own line names its own id; one with no id yet names none.
        std::fs::write(&sheet, "- [ ] run(demo): plug in the drive? (agent-ask Ab12; close this row when done) <!-- id:dm-1 -->\n- [ ] run(demo): fetch it (agent-ask Cd34; close this row when done)\n").unwrap();
        assert_eq!(ask_row_id(&n, "Ab12").as_deref(), Some("dm-1"));
        assert_eq!(ask_row_id(&n, "Cd34"), None);
        std::fs::remove_dir_all(&n).unwrap();
    }

    #[test]
    fn a_work_profile_sheet_counts() {
        let n = tree("work");
        let dir = n.join("employment/jobs/acme");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("README.md"),
            "- [ ] run(acme): plug in the drive? (agent-ask Wk12; close this row when done)\n",
        )
        .unwrap();
        assert!(ask_row_open(&n, "Wk12"));
    }
}
