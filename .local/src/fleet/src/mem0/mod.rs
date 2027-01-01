//! mem0: the one client of the self-hosted memory server, which `kblab memory`, agent-ask and
//! agent-propose run. `client` holds the config, the credentials and the calls; here are the verbs.
//!
//! `run` is how a runner hands the credentials to a model process that has no sops: they go from this
//! process's memory into that one's environment, never through a shell, an argv or a pipe.

mod client;

use std::os::unix::process::CommandExt;
use std::process::Command;

use client::{Client, Config, Credentials};
use fleet_base::json::{self, Value};

const USAGE: &str = include_str!("usage.txt");
const EX_MISUSE: i32 = 2; // mechanism: the exit code callers of this tool know a bad call by
/// `search`'s row count when `-n` names none.
const TOP_K: &str = "5";

/// One call, its words read.
#[derive(Debug, PartialEq)]
enum Call {
    Search {
        n: String,
        json: bool,
        query: String,
    },
    Show {
        json: bool,
        id: String,
    },
    Add(String),
    Set {
        id: String,
        text: String,
    },
    Drop(String),
    Check,
    Run(Vec<String>),
}

/// The call `args` spell; None for a bad one. A fact is text from its first word on, so an option
/// inside it is stored, not obeyed.
fn parse(args: &[String]) -> Option<Call> {
    let (verb, rest) = args.split_first()?;
    match verb.as_str() {
        "check" => return rest.is_empty().then_some(Call::Check),
        "run" => return (!rest.is_empty()).then(|| Call::Run(rest.to_vec())),
        "search" | "show" | "add" | "set" | "drop" => {}
        _ => return None,
    }
    let free_from = match verb.as_str() {
        "add" => 1,
        "set" => 2,
        _ => usize::MAX,
    };
    let (mut n, mut json, mut words) = (TOP_K.to_string(), false, Vec::<String>::new());
    let mut left = rest.iter();
    while let Some(a) = left.next() {
        match a.as_str() {
            "-n" if verb == "search" => n = left.next().filter(|v| positive(v))?.clone(),
            "--json" if matches!(verb.as_str(), "search" | "show") => json = true,
            "--" => words.extend(left.by_ref().cloned()),
            o if o.starts_with('-') => return None,
            _ => {
                words.push(a.clone());
                if words.len() == free_from {
                    words.extend(left.by_ref().cloned());
                }
            }
        }
    }
    let text = |from: usize| {
        let t = words.get(from..)?.join(" ");
        (!t.trim().is_empty()).then_some(t)
    };
    let only = || (words.len() == 1).then(|| text(0)).flatten();
    Some(match verb.as_str() {
        "search" => Call::Search {
            n,
            json,
            query: text(0)?,
        },
        "show" => Call::Show { json, id: only()? },
        "add" => Call::Add(text(0)?),
        "set" => Call::Set {
            text: text(1)?,
            id: words[0].clone(),
        },
        _ => Call::Drop(only()?),
    })
}

/// A whole number from 1, as `-n` takes it.
fn positive(v: &str) -> bool {
    !v.starts_with('0') && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())
}

/// One memory on a line: its id, its score to two places when it has one, and its text with every run
/// of white space one blank.
fn line(row: &Value) -> String {
    let mut cells = vec![row.at("id").text()];
    if let Some(score) = row.at("score").as_f64() {
        cells.push(json::num((score * 100.0).round() / 100.0));
    }
    let words = row.str_at("memory").split_whitespace();
    cells.push(words.collect::<Vec<_>>().join(" "));
    cells.join("\t")
}

fn show(row: &Value, json: bool) -> String {
    if json {
        row.to_json()
    } else {
        line(row)
    }
}

/// The lines a call prints, or why it failed.
fn answer(call: &Call, mem0: &Client) -> Result<Vec<String>, String> {
    Ok(match call {
        Call::Search { n, json, query } => {
            let rows = mem0.search(query, n)?;
            if *json {
                vec![Value::Arr(rows).to_json()]
            } else {
                rows.iter().map(line).collect()
            }
        }
        Call::Show { json, id } => vec![show(&mem0.get(id)?, *json)],
        Call::Add(fact) => vec![mem0.add(fact)?],
        Call::Set { id, text } => {
            mem0.get(id)?;
            mem0.set(id, text)?;
            vec![line(&mem0.get(id)?)]
        }
        Call::Drop(id) => {
            let row = mem0.get(id)?;
            mem0.drop(id)?;
            vec![line(&row)]
        }
        Call::Check | Call::Run(_) => vec![],
    })
}

/// Become `words`, the config and the credentials in its environment; returns only when it cannot start.
fn become_command(words: &[String], mem0: &Client) -> i32 {
    let mut cmd = Command::new(&words[0]);
    cmd.args(&words[1..]).envs(mem0.exports());
    let e = cmd.exec();
    eprintln!("mem0 run: {}: {e}", words[0]);
    crate::exec_rc(&e)
}

pub fn main(args: &[String]) -> i32 {
    let Some(call) = parse(args) else {
        eprint!("{USAGE}");
        return EX_MISUSE;
    };
    let ready = Config::load().and_then(|c| Ok(Client::new(Credentials::read(&c.secret)?, c)));
    let done = ready.and_then(|mem0| match &call {
        Call::Run(words) => Ok((become_command(words, &mem0), vec![])),
        other => answer(other, &mem0).map(|lines| (0, lines)),
    });
    match done {
        Ok((code, lines)) => {
            lines.iter().for_each(|l| crate::out_line(l));
            code
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(words: &[&str]) -> Option<Call> {
        parse(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn an_option_inside_a_fact_is_text_and_one_before_it_is_refused() {
        assert_eq!(
            call(&["add", "use", "--json", "-n"]),
            Some(Call::Add("use --json -n".into()))
        );
        assert_eq!(
            call(&["set", "id", "-x", "y"]),
            None,
            "the second word of set may not be an option unless -- leads"
        );
        assert_eq!(
            call(&["set", "id", "a", "-x"]),
            Some(Call::Set {
                id: "id".into(),
                text: "a -x".into()
            })
        );
        assert_eq!(call(&["add", "--json", "x"]), None);
        assert_eq!(call(&["add", "--", "-x"]), Some(Call::Add("-x".into())));
    }

    #[test]
    fn a_blank_or_missing_word_is_a_bad_call() {
        for bad in [
            &["search"][..],
            &["search", " "],
            &["search", "-n", "0", "q"],
            &["search", "-n", "x", "q"],
            &["show", "a", "b"],
            &["set", "id"],
            &["set", "id", " "],
            &["drop"],
            &["list", "x"],
            &["check", "x"],
            &["run"],
            &[],
        ] {
            assert_eq!(call(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_row_drops_an_absent_score_and_rounds_one_it_has() {
        let row = |s: &str| json::parse(s).unwrap();
        assert_eq!(
            line(&row(r#"{"id":"a","memory":"likes\n tea","score":0.8712}"#)),
            "a\t0.87\tlikes tea"
        );
        assert_eq!(line(&row(r#"{"id":"b","memory":"no milk"}"#)), "b\tno milk");
    }
}
