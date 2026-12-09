//! The store ops of an add's queue checks (addcheck.rs): what the bash wrappers in lib/add.sh call.
//! Each takes its values as flags (a title may start with `-`).
//!
//! Exit: 0 done (an answer on stdout, a warning on stderr); 1 the op's own no, or a refusal as die
//! said it; addcheck::EX_OWNED a row another item works; row-reopened answers 0, 1 or 2 as the bash
//! function did; 64 a bad call.

use super::addcheck::{self, Checks};
use super::cli::{read_shared, EX_NO};
use super::{hold, owners};
use crate::call::Call;
use crate::clock;
use std::path::Path;

/// The add check ops and their own flags.
const OPS: [(&str, &[&str]); 4] = [
    (
        "owner-check",
        &[
            "--self",
            "--me",
            "--own-plan",
            "--tags",
            "--from",
            "--pr",
            "--plan",
            "--phases",
            "--line",
            "--story-board",
            "--story-row",
            "--running",
            "--project",
            "--area",
            "--held",
        ],
    ),
    ("finished-ok", &["--slug", "--text", "--from"]),
    ("row-reopened", &["--row", "--since", "--profile"]),
    ("named-row", &["--title"]),
];

/// A value flag the wrapper always passes; unset reads empty.
fn v<'a>(c: &'a Call, name: &str) -> &'a str {
    c.flag(name).unwrap_or("")
}

/// row_reopened over the real notes log.
fn reopened(row: &str, finished: &str, profile: &str) -> i32 {
    addcheck::reopened(row, finished, profile, clock::now(), |args| {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        hold::run("notes", &a, &[])
    })
}

/// `owner-check`: the owner checks the values name, the queue read once; a refusal on stderr.
fn op_owner_check(c: &Call) -> Result<i32, String> {
    let q = Checks {
        slug: v(c, "--self"),
        me: v(c, "--me"),
        own_plan: v(c, "--own-plan"),
        tags: v(c, "--tags"),
        from: v(c, "--from"),
        pr: v(c, "--pr"),
        plan: v(c, "--plan"),
        phases: v(c, "--phases"),
        line: v(c, "--line"),
        story_board: v(c, "--story-board"),
        story_row: v(c, "--story-row"),
        running: v(c, "--running"),
        project: v(c, "--project"),
        area: v(c, "--area"),
    };
    if !q.any() {
        return Ok(0);
    }
    let dir = Path::new(c.need("--dir")?);
    let said = match read_shared(c, dir, || owners::active_items(dir))? {
        Ok(items) => addcheck::check(&items, &q)?,
        Err(_busy) => addcheck::unread(&q),
    };
    for l in &said.err {
        eprintln!("{l}");
    }
    Ok(said.rc)
}

pub fn op(c: &Call) -> Option<Result<i32, String>> {
    let (_, own) = OPS.iter().find(|(o, _)| *o == c.op)?;
    if let Err(e) = c.only(own) {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "owner-check" => op_owner_check(c),
        "finished-ok" => c.need("--dir").map(|d| {
            if let Some(why) = addcheck::finished(
                Path::new(d),
                v(c, "--slug"),
                v(c, "--text"),
                v(c, "--from"),
                reopened,
            ) {
                println!("{why}");
            }
            0
        }),
        "row-reopened" => Ok(reopened(v(c, "--row"), v(c, "--since"), v(c, "--profile"))),
        "named-row" => Ok(addcheck::named_row(v(c, "--title")).map_or(EX_NO, |id| {
            println!("{id}");
            0
        })),
        _ => unreachable!("OPS lists every op"),
    })
}

#[cfg(test)]
mod tests {
    use super::super::cli::run;
    use crate::test_util::{write, Scratch};

    fn exit(dir: &std::path::Path, args: &[&str]) -> i32 {
        let mut v: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        v.extend(["--dir".into(), dir.display().to_string()]);
        run(&v)
    }

    #[test]
    fn the_add_check_ops_keep_their_exits() {
        let s = Scratch::new("addops");
        let d = &s.0;
        write(&d.join("running/1-a.md"), "slug: a\nrow: ar:ar-1\n---\nx\n");
        let check = |extra: &[&str]| {
            let mut a = vec!["owner-check", "--held", "--self", "new"];
            a.extend(extra);
            exit(d, &a)
        };
        assert_eq!(check(&[]), 0, "no value, no check");
        assert_eq!(check(&["--from", "board:ar:ar-1"]), addcheck::EX_OWNED);
        assert_eq!(
            check(&["--story-board", "ar", "--story-row", "ar-1"]),
            addcheck::EX_OWNED
        );
        assert_eq!(check(&["--story-board", "ar", "--story-row", "ar-2"]), 0);
        assert_eq!(check(&["--nope", "x"]), crate::call::EX_USAGE);
        assert_eq!(exit(d, &["finished-ok", "--slug", "a"]), 0);
        assert_eq!(exit(d, &["named-row", "--title", "ar-1: x"]), 0);
        assert_eq!(exit(d, &["named-row", "--title", "x"]), 1);
        assert_eq!(
            exit(d, &["row-reopened", "--row", "ar:ar-1", "--since", ""]),
            2
        );
    }

    use super::addcheck;
}
