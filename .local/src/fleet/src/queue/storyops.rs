//! The store ops of an add's story row (story.rs): what the bash wrappers in lib/add.sh call. Each
//! takes its values as flags (a title may start with `-`); a flag that is a yes or no takes `1` or
//! nothing, as the shell variable it stands for held it.
//!
//! Exit: 0 done (lines for the caller on stdout, warnings on stderr); 1 a refusal as `die` said it
//! (link-row), or no answer (project-board); 64 a bad call, and a queue that could not be read (the wrapper's
//! store_rc stops the command on it).

use super::admitops::v;
use super::cli::{read_shared, EX_NO};
use super::owners;
use super::story::{self, Notes, Real, Said};
use super::storyfile::{self, Filing};
use super::storyprio::{self, Names};
use crate::call::Call;
use project_map::Registry;
use std::cell::RefCell;
use std::path::Path;

const OPS: [(&str, &[&str]); 10] = [
    ("project-board", &["--project", "--map"]),
    ("row-brief", &["--words", "--body"]),
    (
        "file-story",
        &[
            "--project",
            "--title",
            "--priority",
            "--epic",
            "--want",
            "--body",
            "--keep",
            "--gates",
            "--tags",
            "--item",
            "--plan",
            "--takes",
            "--why",
            "--owed",
            "--repeat",
            "--overlap-out",
            "--in-session",
            "--map",
            "--held",
        ],
    ),
    (
        "link-row",
        &["--row", "--project", "--own-plan", "--map", "--held"],
    ),
    ("prior-story", &["--slug", "--project", "--map"]),
    (
        "brief-to-row",
        &["--project", "--profile", "--row", "--task"],
    ),
    ("board-row-priority", &["--project", "--row", "--default"]),
    ("row-prio-write", &["--file", "--priority"]),
    ("row-prios", &["--states", "--feed"]),
    (
        "takes-warn",
        &[
            "--plan",
            "--from",
            "--title",
            "--text",
            "--story-row",
            "--row",
            "--epic",
            "--takes",
        ],
    ),
];

fn yes(c: &Call, flag: &str) -> bool {
    !v(c, flag).is_empty()
}

fn say(said: Said) -> i32 {
    for l in said.out {
        println!("{l}");
    }
    for l in said.err {
        eprintln!("{l}");
    }
    0
}

pub(super) fn registry(c: &Call) -> Option<Registry> {
    Registry::from_path(Path::new(v(c, "--map")))
}

/// Why a row's owner could not be read: a lock that stayed busy (the miss is written) is told apart
/// from any other failure, which stops the whole command as `store_rc` stops it.
#[derive(Debug, PartialEq)]
pub(super) enum Unread {
    Busy,
    Stop(String),
}

/// The slug of a live item that works the row `<board>:<id>`, read under the shared queue lock unless the
/// caller holds one.
pub(super) fn row_owner(
    c: &Call,
    dir: &Path,
    own_plan: &str,
    row: &str,
) -> Result<Option<String>, Unread> {
    match read_shared(c, dir, || owners::active_items(dir)) {
        Ok(Ok(items)) => story::row_owner(&items, row, own_plan).map_err(Unread::Stop),
        Ok(Err(_)) => Err(Unread::Busy),
        Err(e) => Err(Unread::Stop(e)),
    }
}

fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    match c.op.as_str() {
        "project-board" => Ok(project_board(c)),
        "row-brief" => {
            print!("{}", story::row_brief(v(c, "--words"), v(c, "--body")));
            Ok(0)
        }
        "file-story" => file_story(c, n),
        "link-row" => link_row(c, n),
        "prior-story" => prior_story(c, n),
        "brief-to-row" => Ok(say(storyfile::brief_to_row(
            n,
            v(c, "--project"),
            v(c, "--profile"),
            v(c, "--row"),
            v(c, "--task"),
        ))),
        _ => prio_op(c, n),
    }
}

fn project_board(c: &Call) -> i32 {
    let Some(r) = registry(c) else { return EX_NO };
    let (b, l, k) = story::project_board(&r, v(c, "--project"));
    println!("{b}\t{l}\t{k}");
    0
}

/// The values of an add as file_story takes them.
fn filing<'a>(c: &'a Call) -> Filing<'a> {
    Filing {
        project: v(c, "--project"),
        title: v(c, "--title"),
        priority: v(c, "--priority"),
        epic: v(c, "--epic"),
        want: v(c, "--want"),
        body: v(c, "--body"),
        keep: v(c, "--keep"),
        gates: v(c, "--gates"),
        tags: v(c, "--tags"),
        item: v(c, "--item"),
        plan: v(c, "--plan"),
        takes: v(c, "--takes"),
        why: v(c, "--why"),
        owed: yes(c, "--owed"),
        repeat: yes(c, "--repeat"),
        overlap_out: yes(c, "--overlap-out"),
        in_session: yes(c, "--in-session"),
    }
}

fn file_story(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let Some(reg) = registry(c) else { return Ok(0) };
    file_with(c, dir, &reg, n, &filing(c)).map(say)
}

/// File `f`'s story row (storyfile::file_story), its taken rows' owners read from the queue at `dir`.
/// A taken row whose owner cannot be read is not free: nothing is filed, and a failure that is not
/// a busy lock stops the command (the Err), as live_owner's store_rc did.
pub(super) fn file_with(
    c: &Call,
    dir: &Path,
    reg: &Registry,
    n: &dyn Notes,
    f: &Filing,
) -> Result<Said, String> {
    let stop = RefCell::new(None);
    let owned = |row: &str| match row_owner(c, dir, f.plan, row) {
        Ok(o) => Ok(o.is_some()),
        Err(Unread::Busy) => Err(()),
        Err(Unread::Stop(e)) => {
            *stop.borrow_mut() = Some(e);
            Err(())
        }
    };
    let said = storyfile::file_story(n, reg, &owned, f);
    match stop.into_inner() {
        Some(e) => Err(e),
        None => Ok(said),
    }
}

fn link_row(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let map = v(c, "--map");
    let Some(reg) = registry(c) else {
        eprintln!(
            "agent-queue: --row {}: {} has no agent board (no lab or code in {map}, nor a board key naming one)",
            v(c, "--row"),
            v(c, "--project")
        );
        return Ok(1);
    };
    let own = v(c, "--own-plan");
    let stop = RefCell::new(None);
    let owner = |row: &str| {
        row_owner(c, dir, own, row).map_err(|u| {
            if let Unread::Stop(e) = u {
                *stop.borrow_mut() = Some(e);
            }
        })
    };
    let linked = storyfile::link_row(n, &reg, map, &owner, v(c, "--row"), v(c, "--project"));
    if let Some(e) = stop.into_inner() {
        return Err(e);
    }
    Ok(match linked {
        Ok(t) => {
            println!("{t}");
            0
        }
        Err(why) => {
            eprintln!("agent-queue: {why}");
            1
        }
    })
}

fn prior_story(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?);
    let Some(reg) = registry(c) else { return Ok(0) };
    if let Some(t) = storyfile::prior_story(n, &reg, dir, v(c, "--slug"), v(c, "--project")) {
        println!("{t}");
    }
    Ok(0)
}

/// The ops that read or write a row's priority, and the warning of the rows a task names.
fn prio_op(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    match c.op.as_str() {
        "board-row-priority" => println!(
            "{}",
            storyprio::board_row_priority(n, v(c, "--project"), v(c, "--row"), v(c, "--default"))
        ),
        "row-prio-write" => {
            if let Some(l) = storyprio::row_prio_write(n, v(c, "--file"), v(c, "--priority")) {
                eprintln!("{l}");
            }
        }
        "row-prios" => {
            let dir = Path::new(c.need("--dir")?);
            let states: Vec<&str> = v(c, "--states").split_whitespace().collect();
            if let Some((j, feed)) = storyprio::row_prios(n, dir, &states) {
                // --feed: the board read itself, for the listing's sizes (sizing_join) to reuse. A
                // failed write costs only that reuse: sizing_join reads the board itself.
                let f = v(c, "--feed");
                if !f.is_empty() {
                    if let Err(e) = std::fs::write(f, feed) {
                        eprintln!("row-prios: {f}: {e}");
                    }
                }
                println!("{j}");
            }
        }
        "takes-warn" => {
            let names = Names {
                plan: v(c, "--plan"),
                from: v(c, "--from"),
                title: v(c, "--title"),
                text: v(c, "--text"),
                story_row: v(c, "--story-row"),
                row: v(c, "--row"),
                epic: v(c, "--epic"),
                takes: v(c, "--takes"),
            };
            for l in storyprio::takes_warn(n, &names) {
                eprintln!("{l}");
            }
        }
        _ => unreachable!("OPS lists every op"),
    }
    Ok(0)
}

pub fn op(c: &Call) -> Option<Result<i32, String>> {
    let (_, own) = OPS.iter().find(|(o, _)| *o == c.op)?;
    if let Err(e) = c.only(own) {
        return Some(Err(e));
    }
    Some(run(c, &Real))
}

#[cfg(test)]
mod tests {
    use super::super::cli::run;
    use crate::test_util::{write, Scratch};

    const MAP: &str = r#"{"trackers":{"ar":{"lab":"home","code":"ar"},"dotfiles":{"owner":"ar"},"nolab":{"code":"x"}}}"#;

    fn exit(dir: &std::path::Path, args: &[&str]) -> i32 {
        let mut v: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        v.extend(["--dir".into(), dir.display().to_string()]);
        run(&v)
    }

    #[test]
    fn the_story_ops_keep_their_exits() {
        let s = Scratch::new("storyops");
        let d = &s.0;
        let map = d.join("map.json");
        write(&map, MAP);
        let map = map.display().to_string();
        let go = |op: &'static str, extra: &[&str]| {
            let mut a = vec![op, "--map", map.as_str()];
            a.extend(extra);
            exit(d, &a)
        };
        assert_eq!(go("project-board", &["--project", "dotfiles"]), 0);
        assert_eq!(
            exit(
                d,
                &[
                    "project-board",
                    "--project",
                    "x",
                    "--map",
                    "/nonexistent.json"
                ]
            ),
            1
        );
        assert_eq!(
            exit(d, &["row-brief", "--words", "a", "--body", "-a\nb"]),
            0
        );
        // A project with no lab refuses a linked row, as `die` did.
        let link = [
            "--held",
            "--row",
            "x-1",
            "--project",
            "nolab",
            "--own-plan",
            "",
        ];
        assert_eq!(go("link-row", &link), 1);
        // A project with no sheet files nothing and is not a failure; a queue with no rows has no priorities to read.
        assert_eq!(
            go(
                "file-story",
                &["--held", "--project", "nolab", "--title", "t"]
            ),
            0
        );
        assert_eq!(exit(d, &["row-prios", "--states", "queued running"]), 0);
        assert_eq!(go("prior-story", &["--slug", "x", "--project", "nolab"]), 0);
        // A flag the op does not take is a bad call.
        assert_eq!(
            exit(d, &["takes-warn", "--nope", "x"]),
            crate::call::EX_USAGE
        );
        assert_eq!(
            exit(d, &["row-brief", "--title", "x"]),
            crate::call::EX_USAGE
        );
    }

    #[test]
    fn a_rows_owner_is_the_live_item_that_works_it() {
        let s = Scratch::new("storyops-owner");
        let d = &s.0;
        write(&d.join("running/1-a.md"), "slug: a\nrow: ar:ar-1\n---\nx\n");
        let call = crate::call::Call::parse(
            &[
                "link-row".to_string(),
                "--dir".into(),
                d.display().to_string(),
                "--held".into(),
            ],
            &["--held"],
        )
        .unwrap();
        assert_eq!(
            super::row_owner(&call, d, "", "ar:ar-1"),
            Ok(Some("a".into()))
        );
        assert_eq!(super::row_owner(&call, d, "", "ar:ar-2"), Ok(None));
    }
}
