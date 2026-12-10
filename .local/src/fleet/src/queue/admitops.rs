//! The store ops of intake admission (admit.rs): what the bash wrappers in lib/holds.sh call. Each
//! takes its values as flags (a title or a command may start with `-`); land-step also reads the hold
//! world its wrapper passes (`cli::HOLD_WORLD`).
//!
//! Exit: 0 done (the answer on stdout); 1 the op's own no; admit::EX_HELD and admit::EX_GATED an add
//! the queue does not take; 64 a call or a refusal the op prints as `agent-queue: <why>`.

use super::admit::{self, Said};
use super::cli::{hold_world, only_world, EX_NO};
use super::{hold, writers};
use crate::call::Call;
use crate::clock;
use std::path::{Path, PathBuf};

/// The admission ops: each with whether it reads the hold world, and its own flags.
const OPS: [(&str, bool, &[&str]); 11] = [
    (
        "admission-log",
        false,
        &[
            "--days",
            "--log",
            "--from",
            "--project",
            "--slug",
            "--title",
            "--why",
        ],
    ),
    (
        "admission",
        false,
        &["--days", "--log", "--runnable", "--json"],
    ),
    ("land-step", true, &["--item", "--title", "--line", "--pr"]),
    ("job-check", false, &["--run", "--running"]),
    (
        "job-admit",
        false,
        &["--mode", "--run", "--running", "--text"],
    ),
    (
        "job-keep-gates",
        false,
        &["--mode", "--pulled", "--after-rows"],
    ),
    ("row-guard", false, &["--row", "--shaped", "--from"]),
    (
        "row-door",
        false,
        &["--row", "--running", "--board", "--profile"],
    ),
    ("story-refused", false, &["--story", "--slug"]),
    (
        "overflow-say",
        false,
        &["--kept", "--project", "--name", "--gates"],
    ),
    (
        "board-hold",
        false,
        &["--row", "--from", "--slug", "--gates", "--board", "--lab"],
    ),
];

/// A value flag the wrapper always passes; unset reads empty.
pub(super) fn v<'a>(c: &'a Call, name: &str) -> &'a str {
    c.flag(name).unwrap_or("")
}

fn say(s: &Said) -> i32 {
    for l in &s.err {
        eprintln!("{l}");
    }
    if let Some(o) = &s.out {
        println!("{o}");
    }
    s.rc
}

/// The held-days window, or None with why on stderr.
fn days(c: &Call) -> Option<i64> {
    match admit::held_days(v(c, "--days")) {
        Ok(d) => Some(d),
        Err(why) => {
            if !why.is_empty() {
                eprintln!("{why}");
            }
            None
        }
    }
}

/// `admission-log --from --project --slug --title --why`: one line in `--log`, which keeps the
/// window only; exit 1, the log left as it is, when the window cannot be read. Called under the
/// queue lock: the log is rewritten through a tmp file.
fn op_admission_log(c: &Call) -> Result<i32, String> {
    let Some(d) = days(c) else { return Ok(EX_NO) };
    let log = Path::new(c.need("--log")?);
    let now = clock::now();
    let at = clock::utc_z(now);
    let line = [
        ("at", at.as_str()),
        ("from", v(c, "--from")),
        ("project", v(c, "--project")),
        ("slug", v(c, "--slug")),
        ("title", v(c, "--title")),
        ("why", v(c, "--why")),
    ];
    let old = match std::fs::read_to_string(log) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            // An unread log is left as it is: rewriting it would drop its window.
            eprintln!("agent-queue: {}: {e}", log.display());
            return Ok(EX_NO);
        }
    };
    let body = admit::log_rewrite(&old, &admit::since(d, now), &line);
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = log.with_extension("jsonl.tmp");
    std::fs::write(&tmp, body)
        .and_then(|()| std::fs::rename(&tmp, log))
        .map_err(|e| format!("{}: {e}", log.display()))?;
    Ok(0)
}

/// `admission --runnable N [--json]`: the verb's line over `--log`.
fn op_admission(c: &Call) -> Result<i32, String> {
    let runnable: u64 = c
        .need("--runnable")?
        .parse()
        .map_err(|_| "admission: --runnable is a whole number".to_string())?;
    let d = days(c).ok_or("the held-days window could not be read")?;
    let log = std::fs::read_to_string(c.need("--log")?).unwrap_or_default();
    let (b, u) = admit::counts(&log, &admit::since(d, clock::now()));
    println!(
        "{}",
        admit::admission_line(runnable, b, u, d, c.flag("--json").is_some())
    );
    Ok(0)
}

fn op_land_step(c: &Call) -> Result<i32, String> {
    let w = hold_world(c)?;
    let mut e = hold::Eval::new(&w);
    let step = admit::land_step(
        v(c, "--item"),
        v(c, "--title"),
        v(c, "--line"),
        v(c, "--pr"),
        |r| e.pr_state(r),
    );
    Ok(i32::from(!step))
}

/// Where the agentctl runner confs live: AGENTCTL_CONF_DIR, else the stowed ones.
fn conf_dir() -> PathBuf {
    match std::env::var_os("AGENTCTL_CONF_DIR") {
        Some(d) if !d.is_empty() => d.into(),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config/agentctl/agents"),
    }
}

fn op_job_admit(c: &Call) -> Result<i32, String> {
    let text = admit::job_admit(
        v(c, "--mode"),
        v(c, "--run"),
        v(c, "--running"),
        v(c, "--text"),
        &conf_dir(),
    )?;
    if let Some(t) = text {
        println!("{t}");
    }
    Ok(0)
}

fn op_board_hold(c: &Call) -> Result<i32, String> {
    let (row, board) = (v(c, "--row"), v(c, "--board"));
    let tags: Vec<String> = v(c, "--gates")
        .split_whitespace()
        .map(String::from)
        .collect();
    let gate = || {
        let at = format!("{board}:{row}");
        let (hint, ok) = writers::gate_row(&at, v(c, "--lab"), "agent", &tags);
        if ok {
            Ok(at)
        } else {
            Err(hint)
        }
    };
    admit::board_hold(row, v(c, "--from"), v(c, "--slug"), v(c, "--gates"), gate).map(|s| say(&s))
}

/// A refusal message with its exit, or 0 when there is none.
fn refuse(msg: Option<String>, rc: i32) -> i32 {
    msg.map_or(0, |m| {
        eprintln!("{m}");
        rc
    })
}

/// The op `c` names, none when it is not an admission op.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    let (_, world, own) = OPS.iter().find(|(o, _, _)| *o == c.op)?;
    let flags = if *world {
        only_world(c, own)
    } else {
        c.only(own)
    };
    if let Err(e) = flags {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "admission-log" => op_admission_log(c),
        "admission" => op_admission(c),
        "land-step" => op_land_step(c),
        "job-check" => admit::job_check(v(c, "--run"), v(c, "--running"), &conf_dir()).map(|()| 0),
        "job-admit" => op_job_admit(c),
        "job-keep-gates" => admit::job_keep_gates(
            v(c, "--mode"),
            v(c, "--pulled") == "1",
            v(c, "--after-rows"),
        )
        .map(|()| 0),
        "row-guard" => {
            admit::row_guard(v(c, "--row"), v(c, "--shaped"), v(c, "--from")).map(|()| 0)
        }
        "row-door" => {
            let row = v(c, "--row");
            let cmd = admit::promote_cmd(v(c, "--board"), v(c, "--profile"), row);
            Ok(refuse(
                admit::row_door(row, v(c, "--running"), &cmd),
                admit::EX_HELD,
            ))
        }
        "story-refused" => Ok(refuse(
            admit::story_refused(v(c, "--story"), v(c, "--slug")),
            admit::EX_GATED,
        )),
        "overflow-say" => Ok(say(&admit::overflow_said(
            v(c, "--kept"),
            v(c, "--project"),
            v(c, "--name"),
            v(c, "--gates"),
        ))),
        "board-hold" => op_board_hold(c),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> i32 {
        super::super::cli::run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_log_op_writes_its_line_and_refuses_a_bad_window() {
        let s = crate::test_util::Scratch::new("admitops-log");
        let log = s.0.join("q/admission.jsonl");
        let l = log.display().to_string();
        let base = [
            "admission-log",
            "--log",
            &l,
            "--from",
            "human",
            "--project",
            "p",
            "--slug",
            "a",
            "--title",
            "-t",
            "--why",
            "board-only",
        ];
        let mut bad = base.to_vec();
        bad.extend(["--days", "0"]);
        assert_eq!(run(&bad), EX_NO);
        assert!(!log.exists(), "a bad window writes nothing");
        let mut ok = base.to_vec();
        ok.extend(["--days", "7"]);
        assert_eq!(run(&ok), 0);
        assert_eq!(run(&ok), 0);
        let body = std::fs::read_to_string(&log).unwrap();
        assert_eq!(body.lines().count(), 2);
        assert!(body.contains(r#""title":"-t","why":"board-only"}"#));
        assert_eq!(admit::counts(&body, "2000-01-01T00:00:00Z"), (1, 0));
        assert_eq!(
            run(&["admission", "--log", &l, "--days", "7", "--runnable", "x"]),
            64
        );
        assert_eq!(
            run(&["admission", "--log", &l, "--days", "", "--runnable", "1"]),
            64
        );
    }

    /// `op` with each flag given its value.
    fn call(op: &str, flags: &[(&str, &str)]) -> i32 {
        let mut a = vec![op];
        for (k, v) in flags {
            a.extend([*k, *v]);
        }
        run(&a)
    }

    #[test]
    fn the_door_and_the_story_keep_their_exits() {
        let door = |running| {
            call(
                "row-door",
                &[
                    ("--row", "ar-1"),
                    ("--running", running),
                    ("--board", "b"),
                    ("--profile", ""),
                ],
            )
        };
        assert_eq!(door(""), admit::EX_HELD);
        assert_eq!(door("1"), 0);
        let story = |s| call("story-refused", &[("--story", s), ("--slug", "x")]);
        assert_eq!(story("gated"), admit::EX_GATED);
        assert_eq!(story(""), 0);
    }

    #[test]
    fn the_guards_refuse_with_64() {
        let guard = [("--row", "x"), ("--shaped", ""), ("--from", "")];
        assert_eq!(call("row-guard", &guard), 64);
        let keep = [("--mode", "job"), ("--pulled", "0"), ("--after-rows", "")];
        assert_eq!(call("job-keep-gates", &keep), 64);
        assert_eq!(run(&["row-guard", "--nope", "x"]), 64, "an unknown flag");
    }

    #[test]
    fn an_overflow_and_a_board_hold_keep_their_exits() {
        let say = |kept| {
            call(
                "overflow-say",
                &[
                    ("--kept", kept),
                    ("--project", "p"),
                    ("--name", "x"),
                    ("--gates", ""),
                ],
            )
        };
        assert_eq!(say(""), EX_NO);
        assert_eq!(say("gated"), admit::EX_GATED);
        let hold = |from| {
            call(
                "board-hold",
                &[
                    ("--row", ""),
                    ("--from", from),
                    ("--slug", "x"),
                    ("--gates", ""),
                    ("--board", ""),
                    ("--lab", ""),
                ],
            )
        };
        assert_eq!(hold("board:p:p-1"), admit::EX_HELD);
        assert_eq!(hold("human"), 0);
    }
}
