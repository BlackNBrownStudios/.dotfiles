//! Which rows of the human's sheets are still open: the one reader of the lab sheets
//! (`<notes>/lab/**/README.md`), the work profiles' sheets (`<notes>/employment/**/README.md`) and
//! the outbox (`<notes>/outbox.md`, where a row waits for inbox-triage). agent-ask asks it whether
//! the row an action ask filed is still open (its answer is the row's close), hub-core's
//! `chore_open` whether a chore hold's row is. Only those files: a doc quoting a row is no record
//! of it.

use std::path::Path;

/// What `find` returns for the first line, of an open row (not ticked `[x]`) of a lab sheet or the
/// outbox, its own or its indented `was:` line, that it answers `Some` for. A row is `- [c]` then a space or the line's end.
/// The `was:` line carries the open mark of the row above: inbox-triage retitles a row and keeps the
/// original there. A blank, whitespace-only or unindented line ends the row; other detail lines
/// keep it. A file that cannot be read has no open row: a caller that must not read a closed row from
/// a failure checks `sheets_readable` first.
pub fn find_open_row<T>(notes: &Path, find: &dyn Fn(&str) -> Option<T>) -> Option<T> {
    let open_row = |text: &str| {
        let mut open = false;
        text.lines().find_map(|l| {
            let t = l.trim_start();
            let mark = t.strip_prefix("- [").and_then(|r| {
                let mut c = r.chars();
                let m = c.next()?;
                (c.next()? == ']' && matches!(c.next(), None | Some(' '))).then_some(m)
            });
            if let Some(m) = mark {
                open = !matches!(m, 'x' | 'X');
                return if open { find(t) } else { None };
            }
            if t.is_empty() || t.len() == l.len() {
                open = false;
                return None;
            }
            if open && t.starts_with("was: ") {
                find(t)
            } else {
                None
            }
        })
    };
    let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| open_row(&t));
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
            } else if e.file_name() == "README.md" {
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
    find_open_row(notes, &|t| has(t).then_some(())).is_some()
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
    find_open_row(notes, &|t| ask_named(t, lead))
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
