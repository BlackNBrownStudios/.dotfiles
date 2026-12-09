//! agent-ask's native surface. The read verbs (`list`, `count`, `show`, `decision`,
//! `answer-names`) run here on agent-core's `Ask`, the one reader of an ask file; `store <op>` is
//! the core the bash libs call (the entry's `ask_store`) until the verbs that call it are ported.
//! `store` is not a user verb; its ops (a bare `--` before the words ends the flags):
//! - `parked FILE`: exit 0 when FILE's `parked_until` is still ahead, else 1.
//! - `named-options [--one] OPTIONS TEXT`: each option of `a|b|c` the text names, one a line; with
//!   `--one`, the option alone and no newline when the text names exactly one, else nothing and exit 1.
//! - `picks`: `id TAB options TAB answer` rows on stdin -> `id TAB option` for each answer that
//!   names exactly one option (the judge's scoring reads them in one call, not one per ask).
//! - `decision-line FILE SAID`: the ask's question, the answer SAID and its option's meaning.
//! - `drop [--held] FILE KEY...`: remove those keys' lines in one locked rewrite; `--held`: the
//!   caller holds the project's lock already.
//!
//! A call the op does not know exits EX_USAGE; a verb's usage error exits 2, as the bash did.

use super::{drop, list};
use crate::call::{Call, EX_USAGE};
use crate::clock;
use agent_core::asks::{self, find, named_options, Ask, Scope};
use agent_core::now_secs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The verbs that run natively; every other goes to the bash entry.
pub const VERBS: &[(&str, crate::front::Verb)] = &[
    ("list", list_verb),
    ("count", count_verb),
    ("show", show_verb),
    ("decision", decision_verb),
    ("answer-names", answer_names_verb),
];

const EX_BAD_CALL: i32 = 2; // mechanism: the exit the bash verbs gave a call with no id
const EX_MISSING: i32 = 1; // mechanism: the exit the bash verbs gave for no such ask

/// The project the current directory belongs to: what a call with no project names.
fn here() -> String {
    let cwd =
        std::env::current_dir().map_or_else(|_| ".".into(), |p| p.to_string_lossy().into_owned());
    project_map::project_for_path(&cwd)
}

fn print(out: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(out.as_bytes());
}

/// The scope a project key names: `--all`, else that project's directory.
fn scope_of(key: &str) -> Scope<'_> {
    if key == "--all" {
        Scope::All
    } else {
        Scope::Project(key)
    }
}

/// A `list` call's arguments: the project key (empty: the caller's) and the filter.
fn parse_list(args: &[String], now: i64) -> Result<(String, list::Filter), String> {
    let (mut key, mut f, mut since) = (String::new(), list::Filter::default(), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--pending" => f.want = list::Want::Pending,
            "--parked" => f.want = list::Want::Parked,
            "--open" => f.want = list::Want::Open,
            "--answered" => f.want = list::Want::Answered,
            "--undelivered" => f.undelivered = true,
            "--since" => since = Some(it.next().ok_or("--since needs a value")?.as_str()),
            k => key = k.to_string(),
        }
    }
    f.cutoff = since.and_then(|s| list::cutoff(s, now));
    Ok((key, f))
}

fn list_rows(
    root: &Path,
    args: &[String],
    here: impl Fn() -> String,
    now: i64,
) -> Result<String, String> {
    let (mut key, f) = parse_list(args, now)?;
    if key.is_empty() {
        key = here();
    }
    let rows = list::rows(root, scope_of(&key), &f, now.max(0) as u64);
    Ok(rows.iter().map(|r| format!("{r}\n")).collect())
}

fn list_verb(args: &[String]) -> i32 {
    match list_rows(&asks::root(), args, here, clock::now()) {
        Ok(out) => {
            print(&out);
            0
        }
        Err(e) => {
            eprintln!("agent-ask: list: {e}");
            EX_BAD_CALL
        }
    }
}

/// The count of pending asks (a parked one left out) of the project `key` names.
fn pending_count(root: &Path, key: &str, now: u64) -> usize {
    let f = list::Filter {
        want: list::Want::Pending,
        ..list::Filter::default()
    };
    list::rows(root, scope_of(key), &f, now).len()
}

/// Home's Question count, the one every surface shows, `?` when it cannot be read (ar-4395).
fn fleet_figure() -> String {
    crate::output(
        std::process::Command::new("hub-figure")
            .arg("needs_question")
            .stderr(std::process::Stdio::null()),
    )
    .ok()
    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    .filter(|n| !n.is_empty())
    .unwrap_or_else(|| "?".into())
}

fn count_verb(args: &[String]) -> i32 {
    let key = args
        .first()
        .cloned()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(here);
    if key == "--all" {
        println!("{}", fleet_figure());
    } else {
        println!("{}", pending_count(&asks::root(), &key, now_secs()));
    }
    0
}

/// The ask `args[0]` names, or the exit code and message of a call that names none.
fn ask_named(root: &Path, args: &[String], usage: &str) -> Result<(PathBuf, Ask), (i32, String)> {
    let id = args
        .first()
        .filter(|i| !i.is_empty())
        .ok_or((EX_BAD_CALL, format!("usage: agent-ask {usage} <id>")))?;
    let path = find(root, id).ok_or_else(|| (EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    let ask = Ask::read(&path).ok_or_else(|| (EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    Ok((path, ask))
}

fn show_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (path, _) = ask_named(root, args, "show")?;
    std::fs::read(&path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| (EX_MISSING, format!("agent-ask: {}: {e}", path.display())))
}

/// The human's answer on one line, empty for an ask they have not answered.
fn decision_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (_, ask) = ask_named(root, args, "decision")?;
    let human = matches!(ask.get("answered_by"), "" | "human");
    Ok(if ask.get("status") == "answered" && human {
        format!("{}\n", ask.decision_line(ask.get("answer")))
    } else {
        String::new()
    })
}

/// Each option the answer names, one a line; nothing for an ask with no options or no answer.
fn answer_names_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (_, ask) = ask_named(root, args, "answer-names")?;
    let (options, answer) = (ask.get("options"), ask.get("answer"));
    if options.is_empty() || answer.is_empty() {
        return Ok(String::new());
    }
    Ok(named_options(options, answer)
        .iter()
        .map(|o| format!("{o}\n"))
        .collect())
}

fn finish(r: Result<String, (i32, String)>) -> i32 {
    match r {
        Ok(out) => {
            print(&out);
            0
        }
        Err((code, msg)) => {
            eprintln!("{msg}");
            code
        }
    }
}

fn show_verb(args: &[String]) -> i32 {
    finish(show_in(&asks::root(), args))
}

fn decision_verb(args: &[String]) -> i32 {
    finish(decision_in(&asks::root(), args))
}

fn answer_names_verb(args: &[String]) -> i32 {
    finish(answer_names_in(&asks::root(), args))
}

/// `id TAB option` for each row of `id TAB options TAB answer` whose answer names exactly one of
/// the options (an answer typed in a session has its `in session: ` stamp dropped first).
fn picks(rows: &str) -> String {
    let mut out = String::new();
    for row in rows.lines() {
        let mut cells = row.splitn(3, '\t');
        let (Some(id), Some(options), Some(answer)) = (cells.next(), cells.next(), cells.next())
        else {
            continue;
        };
        let answer = answer.strip_prefix("in session: ").unwrap_or(answer);
        if let [one] = named_options(options, answer).as_slice() {
            out.push_str(&format!("{id}\t{one}\n"));
        }
    }
    out
}

/// The one thing a `store` op produced: its stdout, and its exit code.
type Out = (String, i32);

fn dispatch(c: &Call) -> Result<Out, String> {
    let lines = |v: Vec<String>| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    match c.op.as_str() {
        "parked" => {
            let ask = Ask::read(Path::new(c.word(0, "a file")?));
            Ok((
                String::new(),
                i32::from(!ask.is_some_and(|a| a.parked(now_secs()))),
            ))
        }
        "named-options" => {
            let (options, text) = (c.word(0, "options")?, c.word(1, "text")?);
            let named = named_options(options, text);
            Ok(if c.flag("--one").is_none() {
                (lines(named), 0)
            } else if let [one] = named.as_slice() {
                (one.clone(), 0)
            } else {
                (String::new(), 1)
            })
        }
        "picks" => {
            let mut rows = String::new();
            std::io::stdin()
                .read_to_string(&mut rows)
                .map_err(|e| format!("picks: stdin: {e}"))?;
            Ok((picks(&rows), 0))
        }
        "decision-line" => {
            let (file, said) = (c.word(0, "a file")?, c.word(1, "the answer")?);
            let ask = Ask::read(Path::new(file)).ok_or(format!("no ask file {file}"))?;
            Ok((format!("{}\n", ask.decision_line(said)), 0))
        }
        "drop" => {
            let file = c.word(0, "a file")?;
            let keys = &c.words[1..];
            let held = c.flag("--held").is_some();
            Ok(match drop::drop_keys(Path::new(file), keys, held) {
                Ok(()) => (String::new(), 0),
                Err(e) => {
                    eprintln!("agent-ask: store: drop {file}: {e}");
                    (String::new(), EX_MISSING)
                }
            })
        }
        op => Err(format!("no op {op}")),
    }
}

pub fn store(args: &[String]) -> i32 {
    match Call::parse(args, &["--one", "--held"]).and_then(|c| dispatch(&c)) {
        Ok((out, code)) => {
            print(&out);
            code
        }
        Err(e) => {
            eprintln!("agent-ask: store: {e}");
            EX_USAGE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn seed(s: &Scratch) -> PathBuf {
        let root = s.0.join("asks");
        write(
            &root.join("demo/A1.md"),
            "id: A1\nproject: demo\nstatus: pending\nquestion: ok?\noptions: a|b\n",
        );
        write(
            &root.join("demo/A2.md"),
            "id: A2\nproject: demo\nstatus: answered\nquestion: go?\noptions: approve|hold\noption_notes: ship it|wait\nanswer: Approve.\nanswered_by: human\n",
        );
        write(&root.join("other/B1.md"), "id: B1\nproject: other\nstatus: pending\nquestion: x?\nparked_until: 2999-01-01T00:00:00Z\n");
        write(&root.join("demo/notes.txt"), "not an ask");
        root
    }

    fn ids(out: &str) -> Vec<&str> {
        out.lines().filter_map(|l| l.split('\t').next()).collect()
    }

    #[test]
    fn list_takes_the_project_the_flags_and_the_callers_project_by_default() {
        let s = Scratch::new("ask-list");
        let root = seed(&s);
        let now = clock::now();
        let go = |a: &[&str]| list_rows(&root, &args(a), || "demo".into(), now).unwrap();
        let mut all = ids(&go(&["--all"]))
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        all.sort();
        assert_eq!(all, ["A1", "A2", "B1"]);
        assert_eq!(ids(&go(&[])).len(), 2, "no key: the caller's project");
        assert_eq!(ids(&go(&["other"])), ["B1"]);
        assert_eq!(ids(&go(&["--all", "--pending"])), ["A1"], "B1 is parked");
        assert_eq!(ids(&go(&["--all", "--parked"])), ["B1"]);
        assert_eq!(ids(&go(&["demo", "--answered"])), ["A2"]);
        assert_eq!(go(&["nobody"]), "", "no such project: no output");
        assert!(list_rows(&root, &args(&["--since"]), || "demo".into(), now).is_err());
    }

    #[test]
    fn count_is_the_pending_asks_with_a_parked_one_left_out() {
        let s = Scratch::new("ask-count");
        let root = seed(&s);
        assert_eq!(pending_count(&root, "demo", now_secs()), 1);
        assert_eq!(pending_count(&root, "other", now_secs()), 0);
        assert_eq!(pending_count(&root, "--all", now_secs()), 1);
        assert_eq!(pending_count(&root, "nobody", now_secs()), 0);
    }

    #[test]
    fn show_decision_and_answer_names_read_the_one_ask() {
        let s = Scratch::new("ask-read");
        let root = seed(&s);
        assert!(show_in(&root, &args(&["A1"]))
            .unwrap()
            .starts_with("id: A1\n"));
        assert_eq!(show_in(&root, &args(&[])).unwrap_err().0, 2);
        assert_eq!(
            show_in(&root, &args(&["nope"])).unwrap_err(),
            (1, "agent-ask: no ask 'nope'".into())
        );
        assert_eq!(
            decision_in(&root, &args(&["A2"])).unwrap(),
            "go? Answer: Approve. (ship it)\n"
        );
        assert_eq!(
            decision_in(&root, &args(&["A1"])).unwrap(),
            "",
            "not answered"
        );
        assert_eq!(answer_names_in(&root, &args(&["A2"])).unwrap(), "approve\n");
        assert_eq!(
            answer_names_in(&root, &args(&["A1"])).unwrap(),
            "",
            "no answer"
        );
        assert_eq!(answer_names_in(&root, &args(&[])).unwrap_err().0, 2);
    }

    #[test]
    fn a_decision_is_only_the_humans() {
        let s = Scratch::new("ask-decision");
        let root = s.0.join("asks");
        write(
            &root.join("p/J.md"),
            "id: J\nstatus: answered\nanswered_by: judge\nquestion: q?\nanswer: a\n",
        );
        assert_eq!(decision_in(&root, &args(&["J"])).unwrap(), "");
    }

    fn run(a: &[&str]) -> Result<Out, String> {
        Call::parse(&args(a), &["--one", "--held"]).and_then(|c| dispatch(&c))
    }

    #[test]
    fn the_named_options_op_prints_each_or_the_one() {
        assert_eq!(
            run(&["named-options", "--", "a|b|c", "go with b"])
                .unwrap()
                .0,
            "b\n"
        );
        assert_eq!(
            run(&["named-options", "--", "a|b", "a new problem"])
                .unwrap()
                .0,
            ""
        );
        assert_eq!(
            run(&["named-options", "--", "a|b", "--b"]).unwrap().0,
            "b\n",
            "a text that opens with -- is a word"
        );
        assert_eq!(
            run(&["named-options", "--one", "--", "x|y", "x or y"]).unwrap(),
            (String::new(), 1),
            "not one option: nothing printed and a failure, as the bash named_option was"
        );
        assert_eq!(
            run(&["named-options", "--one", "--", "x|y", "Y"])
                .unwrap()
                .0,
            "y"
        );
    }

    #[test]
    fn the_parked_decision_line_and_drop_ops() {
        let s = Scratch::new("ask-store");
        let root = seed(&s);
        let r = root.to_string_lossy().into_owned();
        let b1 = format!("{r}/other/B1.md");
        assert_eq!(run(&["parked", "--", &b1]).unwrap().1, 0);
        assert_eq!(run(&["parked", &format!("{r}/demo/A1.md")]).unwrap().1, 1);
        assert_eq!(run(&["parked", "/no/such"]).unwrap().1, 1);
        let a2 = format!("{r}/demo/A2.md");
        assert_eq!(
            run(&["decision-line", "--", &a2, "hold please"]).unwrap().0,
            "go? Answer: hold please (wait)\n"
        );
        assert_eq!(
            run(&["drop", "--", &a2, "answer", "answered_by"])
                .unwrap()
                .1,
            0
        );
        let left = std::fs::read_to_string(&a2).unwrap();
        assert!(
            !left.contains("answer:")
                && !left.contains("answered_by")
                && left.contains("option_notes: ship it|wait"),
            "{left}"
        );
        assert_eq!(
            run(&["drop", "--held", "--", &format!("{r}/demo/none.md"), "x"])
                .unwrap()
                .1,
            1
        );
        assert!(run(&["nope"]).is_err());
        assert!(run(&["decision-line", &a2]).is_err(), "needs the answer");
    }

    #[test]
    fn picks_keeps_the_answers_that_name_exactly_one_option() {
        let rows = "A\ta|b\tgo with b\nB\ta|b\ta or b\nC\tyes|no\tin session: No.\nD\tyes|no\tmaybe\nbad row\n";
        assert_eq!(picks(rows), "A\tb\nC\tno\n");
        assert_eq!(picks(""), "");
    }

    #[test]
    fn store_with_no_op_or_an_unknown_one_is_a_usage_error() {
        assert_eq!(store(&args(&[])), EX_USAGE);
        assert_eq!(store(&args(&["nope"])), EX_USAGE);
        assert_eq!(store(&args(&["parked"])), EX_USAGE, "needs a file");
    }
}
