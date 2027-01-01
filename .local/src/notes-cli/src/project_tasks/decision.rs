//! A choice is an ask, never a sheet row (`~/.local/src/docs/capabilities.md`): a
//! `decide(area): title` row an automated writer files on the human lane is posted with
//! `agent-ask post` instead, so it carries options and a recommendation and Needs you counts it as
//! a decision. A person's own `decide(` row files as they typed it.
//!
//! The post runs before the ptask lock is taken ([`ask_if_decision`], called from the `ptask`
//! dispatch): the judge may route the question as a physical action, and `agent-ask` then runs
//! `notes ptask add` itself, which would wait on a lock its own parent holds. [`intake::file`],
//! which runs under the lock, refuses the row instead.

use super::*;
use std::process::Command;

/// The command that posts the ask; a test runs a stub script through `sh` instead.
pub(crate) const ASK_RUNNER: &[&str] = &["agent-ask"];

/// `agent-ask`'s `AGENT_ASK_QUESTION_MAX`: a longer question is refused there, so here first.
const QUESTION_MAX: usize = 150; // mechanism: agent-ask's own limit, refused here first to say why

/// The answers a row that names none gets: every choice can be taken or left.
const DEFAULT_OPTIONS: &str = "yes=go ahead|no=leave it as it is";

/// Whether `text` is a `decide(area): title` row.
fn is_decision(text: &str) -> bool {
    crate::md::row_type_area(text).is_some_and(|(t, _)| t == "decide")
}

/// Whether this add is posted as an ask: a `decide(` row, on the human lane, from an automated
/// writer, an intake runner relaying the person's words too (ar-13071: ucp-5058 got in that way).
/// The agent lane's `decide(` rows are board work, not a wait.
pub(super) fn routes_to_ask(lane: Lane, writer: &Writer, text: &str) -> bool {
    lane == Lane::Human && writer.automated && is_decision(text)
}

/// The value of the detail line `key: <value>`, if any line has it.
fn detail<'a>(details: &'a [String], key: &str) -> Option<&'a str> {
    details.iter().flat_map(|d| d.lines()).find_map(|d| {
        d.trim()
            .strip_prefix(key)
            .and_then(|v| v.strip_prefix(':'))
            .map(str::trim)
            .filter(|v| !v.is_empty())
    })
}

/// The `agent-ask post` arguments for the row `text` of project `name`. The title is the
/// question, with its `?` put on; `options:`, `recommend:`, `no-recommend:`, `why:` and
/// `context:` detail lines become the flags of the same name; a session's post with neither of the
/// second and third is refused. A question past [`QUESTION_MAX`] is refused.
fn post_args(name: &str, text: &str, details: &[String]) -> Result<Vec<String>> {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while words.last().is_some_and(|w| w.starts_with('#')) {
        words.pop();
    }
    let bare = words.join(" ");
    let (_, _, title) = crate::md::row_prefix(&bare)
        .with_context(|| format!("'{text}' is not `decide(area): title`"))?;
    let title = title.trim().trim_end_matches(['.', ':', '?']);
    let question = format!("{title}?");
    if question.chars().count() > QUESTION_MAX {
        bail!(
            "a decision is posted as an ask, whose question is one line of at most {QUESTION_MAX} characters (this one is {}); shorten the title and put the background in a `context: <why>` detail line, so nothing was filed",
            question.chars().count()
        );
    }
    let mut args: Vec<String> = ["post", "--project", name, "--options"]
        .map(String::from)
        .into();
    args.push(
        detail(details, "options")
            .unwrap_or(DEFAULT_OPTIONS)
            .to_string(),
    );
    for key in ["recommend", "no-recommend", "why", "context"] {
        if let Some(v) = detail(details, key) {
            args.extend([format!("--{key}"), v.to_string()]);
        }
    }
    args.push(question);
    Ok(args)
}

/// Post the decision row as an ask through `runner`, printing the card `post` prints. A refusal
/// (a second open question in this session, an option with no meaning) is the row's: its stderr
/// is the error and nothing is filed anywhere else.
pub(super) fn post_decision(
    log: &Logger,
    runner: &[&str],
    name: &str,
    text: &str,
    details: &[String],
) -> Result<i32> {
    let args = post_args(name, text, details)?;
    let (bin, lead) = runner.split_first().context("no ask command")?;
    let out = fleet_base::output(Command::new(bin).args(lead).args(&args))
        .with_context(|| format!("cannot run `{bin} post` (is ~/.local/bin/agent-ask on PATH?)"))?;
    if !out.status.success() {
        bail!(
            "`agent-ask post` filed no ask (exit {}). A choice is an ask, not a sheet row (~/.local/src/docs/capabilities.md), so `notes` wrote no row; what `agent-ask` did instead is below:\n{}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    log.info("ptask", &format!("a decision for {name} posted as an ask"));
    // The card goes to stdout, and an attended session's "end your turn on this question" to stderr.
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    print!("{}", String::from_utf8_lossy(&out.stdout));
    Ok(0)
}

/// The `ptask add` of a decision, posted through `runner`: Some(exit) once it is an ask, None for
/// any other row (which files as before). `--to` and `--want` aim a row, and an ask has neither, so
/// they refuse.
pub(crate) fn ask_if_decision(
    runner: &[&str],
    log: &Logger,
    row: &intake::Intake,
) -> Result<Option<i32>> {
    let (text, details) = intake::row_line(row.text.trim(), row.details)?;
    if !routes_to_ask(row.lane, row.writer, text) {
        return Ok(None);
    }
    if row.to.is_some() || row.want.is_some() {
        bail!("a decision is posted as an ask, which has no `--to` or `--want`; drop them, so nothing was posted");
    }
    post_decision(log, runner, row.name, text, &details).map(Some)
}

/// Triage's `ptask file` of an inbox line (`pick` on `name`'s sheet) on the human lane, by an
/// automated writer: each `decide(` row it files as (`rows`, else the line as written) is posted
/// as an ask through `runner` for `project` (else `name`) and taken out of `rows`. Some(exit) when
/// that leaves no row, the line then dropped from the Inbox under the ptask lock; None when rows
/// are left (a split's other rows) or none was a choice, which go on to [`file`] and the human
/// sheet's door there. A routed ask's own row (`(agent-ask <id>;`) is never re-asked; the door
/// keeps it in the Inbox. Runs before the lock, as [`ask_if_decision`] does.
#[allow(clippy::too_many_arguments)]
pub(crate) fn file_decision(
    p: &Profile,
    log: &Logger,
    runner: &[&str],
    name: &str,
    pick: &Pick,
    project: Option<&str>,
    rows: &mut Vec<String>,
    details: &[String],
    lane: Lane,
    writer: &Writer,
) -> Result<Option<i32>> {
    if lane != Lane::Human || !writer.automated {
        return Ok(None);
    }
    let Some((_, content)) = sheet_and_content(p, name)? else {
        return Ok(None);
    };
    let lines = sheet::inbox_lines(&content);
    let Some(line) = picked_line(pick, &lines)?.and_then(|n| lines.iter().find(|l| l.line == n))
    else {
        return Ok(None);
    };
    let texts = if rows.is_empty() {
        vec![line.text.clone()]
    } else {
        rows.clone()
    };
    let (choices, rest): (Vec<String>, Vec<String>) =
        texts.into_iter().partition(|t| is_decision(t));
    if md::agent_tag(&line.text) || choices.is_empty() || line.raw.contains("(agent-ask ") {
        return Ok(None);
    }
    let all: Vec<String> = line.details.iter().chain(details).cloned().collect();
    for choice in &choices {
        let (text, row_details) = intake::row_line(choice.trim(), &all)?;
        post_decision(log, runner, project.unwrap_or(name), text, &row_details)?;
    }
    if !rest.is_empty() {
        *rows = rest;
        return Ok(None);
    }
    let _lock = p.lock(LOCK)?;
    inbox_drop(
        p,
        log,
        name,
        &Pick::Exact(line.raw.clone()),
        "posted as an ask: a choice is an ask, never a sheet row",
    )
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_tasks::inbox_tests::{scratch_add, vault};

    /// A stub `agent-ask`: one argument a line into `<root>/args`, then `out` and the exit code.
    fn stub(root: &Path, out: &str, code: i32) -> PathBuf {
        let script = root.join("ask-stub.sh");
        let body = format!(
            "for a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}/args'\necho '{out}'\nexit {code}\n",
            root.display()
        );
        fs::write(&script, body).unwrap();
        script
    }

    fn run(
        v: &inbox_tests::Vault,
        code: i32,
        text: &str,
        details: &[&str],
    ) -> (Result<i32>, String) {
        let script = stub(&v.root, "asked: ab12", code);
        let script = script.to_string_lossy().to_string();
        let details: Vec<String> = details.iter().map(|d| d.to_string()).collect();
        let r = post_decision(&v.log, &["sh", &script], "scratch", text, &details);
        let args = fs::read_to_string(v.root.join("args")).unwrap_or_default();
        (r, args)
    }

    #[test]
    fn a_decide_row_from_an_agent_on_the_human_lane_routes_to_an_ask() {
        let agent = Writer::outbox_line(None, None);
        let row = "decide(ui): rename the chip? #size/s";
        assert!(routes_to_ask(Lane::Human, &agent, row));
        // NEGATIVE CONTROLS: the agent lane, another type, and a writer that is no agent.
        assert!(!routes_to_ask(Lane::Agent, &agent, row));
        assert!(!routes_to_ask(
            Lane::Human,
            &agent,
            "fix(ui): rename the chip"
        ));
        assert!(!routes_to_ask(
            Lane::Human,
            &agent,
            "run(ui): decide what to do"
        ));
        assert!(!routes_to_ask(Lane::Human, &Writer::human(), row));
    }

    #[test]
    fn the_title_is_the_question_and_the_detail_lines_are_the_flags() {
        let v = vault("decide-ask", "", "");
        let (r, args) = run(
            &v,
            0,
            "decide(ui): rename the chip. #size/s #high",
            &[
                "options: a=rename|b=keep",
                "recommend: a",
                "why: it reads better",
                "context: the chip says N",
            ],
        );
        assert_eq!(r.unwrap(), 0);
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(
            args,
            [
                "post",
                "--project",
                "scratch",
                "--options",
                "a=rename|b=keep",
                "--recommend",
                "a",
                "--why",
                "it reads better",
                "--context",
                "the chip says N",
                "rename the chip?"
            ]
        );
    }

    #[test]
    fn a_taste_row_says_why_it_names_no_pick() {
        let v = vault("decide-taste", "", "");
        let row = ["options: a=blue|b=red", "no-recommend: taste"];
        let (r, args) = run(&v, 0, "decide(ui): which panel colour?", &row);
        assert_eq!(r.unwrap(), 0);
        assert!(args.contains("--no-recommend\ntaste\n"), "{args}");
        assert!(!args.contains("--recommend\n"), "{args}");
    }

    #[test]
    fn a_row_with_no_options_offers_yes_or_no_and_a_question_mark_is_not_doubled() {
        let v = vault("decide-default", "", "");
        let (r, args) = run(&v, 0, "decide(ui): rename the chip?", &[]);
        assert_eq!(r.unwrap(), 0);
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(
            args,
            [
                "post",
                "--project",
                "scratch",
                "--options",
                DEFAULT_OPTIONS,
                "rename the chip?"
            ]
        );
    }

    #[test]
    fn a_question_past_the_ask_limit_is_refused_before_agent_ask_runs() {
        let v = vault("decide-long", "", "");
        let long = format!("decide(ui): {}", "word ".repeat(40));
        let (r, args) = run(&v, 0, &long, &[]);
        assert!(r.unwrap_err().to_string().contains("at most 150"));
        assert!(args.is_empty(), "agent-ask ran: {args}");
    }

    #[test]
    fn a_refused_post_files_no_row_and_says_why() {
        let v = vault("decide-refused", "", "");
        let script = v.root.join("refuse.sh");
        fs::write(
            &script,
            "echo 'One open question per session.' >&2\nexit 2\n",
        )
        .unwrap();
        let script = script.to_string_lossy().to_string();
        let e = post_decision(
            &v.log,
            &["sh", &script],
            "scratch",
            "decide(ui): rename it?",
            &[],
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("filed no ask") && e.contains("One open question"),
            "{e}"
        );
    }

    #[test]
    fn the_entry_posts_a_decision_and_leaves_every_other_row_to_the_sheet() {
        let v = vault("decide-entry", "", "");
        let script = stub(&v.root, "asked: ab12", 0)
            .to_string_lossy()
            .to_string();
        let runner = ["sh", script.as_str()];
        let agent = Writer::outbox_line(None, None);
        let ask = |text: &str, to: Option<&str>, lane: Lane, writer: &Writer| {
            let row = intake::Intake {
                name: "scratch",
                text,
                details: &[],
                to,
                want: None,
                lane,
                writer,
            };
            ask_if_decision(&runner, &v.log, &row)
        };
        assert_eq!(
            ask("decide(ui): rename it? #size/s", None, Lane::Human, &agent).unwrap(),
            Some(0)
        );
        let args = fs::read_to_string(v.root.join("args")).unwrap();
        assert!(args.ends_with("rename it?\n"), "{args}");
        fs::remove_file(v.root.join("args")).unwrap();
        // NEGATIVE CONTROLS: another type, the agent lane and a person's own row post nothing.
        assert_eq!(
            ask("fix(ui): rename it", None, Lane::Human, &agent).unwrap(),
            None
        );
        assert_eq!(
            ask("decide(ui): rename it?", None, Lane::Agent, &agent).unwrap(),
            None
        );
        assert_eq!(
            ask(
                "decide(ui): rename it?",
                None,
                Lane::Human,
                &Writer::human()
            )
            .unwrap(),
            None
        );
        assert!(!v.root.join("args").exists());
        // A row aimed at a release is refused, not posted with the aim dropped.
        let e = ask(
            "decide(ui): rename it?",
            Some("v0.2.0"),
            Lane::Human,
            &agent,
        )
        .unwrap_err();
        assert!(e.to_string().contains("no `--to`"), "{e}");
        assert!(!v.root.join("args").exists());
    }

    #[test]
    fn intake_under_the_lock_refuses_a_decision_and_writes_no_row() {
        let v = vault("decide-intake", "", "");
        let before = v.read();
        let agent = Writer::outbox_line(None, None);
        let e = intake::file(
            &v.p,
            &v.log,
            &scratch_add("decide(ui): rename it?", Lane::Human, &agent),
            None,
        )
        .unwrap_err();
        assert!(e.to_string().contains("a choice is an ask"), "{e}");
        assert_eq!(v.read(), before);
    }

    #[test]
    fn a_hash_number_in_the_title_stays_and_an_options_line_on_a_later_line_counts() {
        let v = vault("decide-title", "", "");
        let (r, args) = run(
            &v,
            0,
            "decide(ci): merge #4992 first or second #size/s",
            &["why: it is older\noptions: a=first|b=second"],
        );
        assert_eq!(r.unwrap(), 0);
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args[4], "a=first|b=second");
        assert_eq!(*args.last().unwrap(), "merge #4992 first or second?");
    }

    const CHOICE: &str = "decide(ucp): give players their own macros #size/m";

    /// `file_decision` of the inbox line `q` on `v` as `rows`, by `w`, through a stub ask.
    fn file_as(v: &inbox_tests::Vault, q: &str, w: &Writer, rows: &mut Vec<String>) -> Option<i32> {
        let script = stub(&v.root, "asked: cd34", 0);
        let script = script.to_string_lossy().to_string();
        let pick = Pick::line(q, false).unwrap();
        let runner = ["sh", script.as_str()];
        let lane = Lane::Human;
        file_decision(
            &v.p,
            &v.log,
            &runner,
            "scratch",
            &pick,
            None,
            rows,
            &[],
            lane,
            w,
        )
        .unwrap()
    }

    /// ucp-5058's shape (ar-13071): triage files the person's line as a `decide(` row, which is
    /// posted as an ask and leaves the Inbox; no row reaches the sheet.
    #[test]
    fn triage_filing_a_line_as_a_choice_posts_an_ask_and_drops_the_line() {
        let inbox = "- Decide if players get their own macros\n\
                     - #agent macros for the agent\n\
                     - run(x): merge 8013 (agent-ask o3x5as; close this row when done)\n";
        let v = vault("decide-file", inbox, "");
        let agent = Writer::outbox_line(None, None);
        let file = |q: &str, w: &Writer| file_as(&v, q, w, &mut vec![CHOICE.to_string()]);
        // NEGATIVE CONTROLS: a person filing by hand, a line for the agent lane, and a routed
        // ask's own row are no post; the door in `file` takes them.
        assert_eq!(file("players get", &Writer::human()), None);
        assert_eq!(file("macros for the agent", &agent), None);
        assert_eq!(file("merge 8013", &agent), None);
        assert!(!v.root.join("args").exists());
        assert_eq!(file("players get", &agent), Some(0));
        let args = fs::read_to_string(v.root.join("args")).unwrap();
        assert_eq!(args.lines().last(), Some("give players their own macros?"));
        let sheet = v.read();
        let inbox = sheet.split("## Tasks").next().unwrap();
        assert!(!inbox.contains("- Decide if players"), "{sheet}");
        assert!(!sheet.contains("decide(ucp)"), "{sheet}");
    }

    /// A split's choice is asked and taken out of its rows; the other rows and the line go on to
    /// `file`.
    #[test]
    fn a_splits_choice_is_asked_and_its_other_rows_go_on_to_file() {
        let v = vault("decide-split", "- players want macros and a bar\n", "");
        let agent = Writer::outbox_line(None, None);
        let mut split = vec![
            CHOICE.to_string(),
            "fix(ui): the macro bar #high".to_string(),
        ];
        assert_eq!(file_as(&v, "players want", &agent, &mut split), None);
        assert_eq!(split, ["fix(ui): the macro bar #high"]);
        let args = fs::read_to_string(v.root.join("args")).unwrap();
        assert_eq!(args.lines().last(), Some("give players their own macros?"));
        assert!(
            v.read().contains("- players want macros"),
            "the line waits for `file`"
        );
    }
}
