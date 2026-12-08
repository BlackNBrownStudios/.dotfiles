//! A choice is an ask, never a sheet row (`~/.local/src/docs/capabilities.md`, ar-8192): a
//! `decide(area): title` row an automated writer files on the human lane is posted with
//! `agent-ask post` instead, so it carries options, a recommendation and a reopen on the answer,
//! and Needs you counts it as a decision. A person's own `decide(` row files as they typed it.

use super::*;
use std::process::Command;

/// The command that posts the ask; a test runs a stub script through `sh` instead.
pub(super) const ASK_RUNNER: &[&str] = &["agent-ask"];

/// `agent-ask`'s `AGENT_ASK_QUESTION_MAX`: a longer question is refused there, so here first.
const QUESTION_MAX: usize = 150;

/// The answers a row that names none gets: every choice can be taken or left.
const DEFAULT_OPTIONS: &str = "yes=go ahead|no=leave it as it is";

/// Whether `text` is a `decide(area): title` row.
fn is_decision(text: &str) -> bool {
    projects::row_type_area(text).is_some_and(|(t, _)| t == "decide")
}

/// Whether this add is posted as an ask: a `decide(` row, on the human lane, from an automated
/// writer ([`Writer::triages`]). The agent lane's `decide(` rows are board work, not a wait.
pub(super) fn routes_to_ask(lane: Lane, writer: &Writer, text: &str) -> bool {
    lane == Lane::Human && writer.triages() && is_decision(text)
}

/// The value of the detail line `key: <value>`, if any line has it.
fn detail<'a>(details: &'a [String], key: &str) -> Option<&'a str> {
    details.iter().find_map(|d| {
        d.trim()
            .strip_prefix(key)
            .and_then(|v| v.strip_prefix(':'))
            .map(str::trim)
            .filter(|v| !v.is_empty())
    })
}

/// The `agent-ask post` arguments for the row `text` of project `name`. The title is the
/// question, with its `?` put on; `options:`, `recommend:`, `why:` and `context:` detail lines
/// become the flags of the same name. A question past [`QUESTION_MAX`] is refused.
fn post_args(name: &str, text: &str, details: &[String]) -> Result<Vec<String>> {
    let bare: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    let bare = bare.join(" ");
    let (_, _, title) = projects::row_prefix(&bare)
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
    for key in ["recommend", "why", "context"] {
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
    let out = Command::new(bin)
        .args(lead)
        .args(&args)
        .output()
        .with_context(|| format!("cannot run `{bin} post` (is ~/.local/bin/agent-ask on PATH?)"))?;
    if !out.status.success() {
        bail!(
            "`agent-ask post` refused the decision, so nothing was filed (a choice is an ask, not a sheet row: ~/.local/src/docs/capabilities.md): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    log.info("ptask", &format!("a decision for {name} posted as an ask"));
    print!("{}", String::from_utf8_lossy(&out.stdout));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_tasks::inbox_tests::vault;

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
    fn a_refused_post_files_nothing_and_says_why() {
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
            e.contains("nothing was filed") && e.contains("One open question"),
            "{e}"
        );
    }
}
