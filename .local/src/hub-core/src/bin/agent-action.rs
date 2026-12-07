//! `agent-action`: the CLI reader of `hub_core::action_table`, the one table of controls the hub
//! TUI and agent-web run too. `agentctl <action>` falls through to it, so every row runs from a
//! terminal with the same params, confirm and commands as its button.
//!
//! ```text
//! agent-action list [record]           every row: name, record, kind, confirm, params, what it does
//! agent-action <name> --help           one row
//! agent-action <name> [k=v ...] [--yes]
//! ```
//!
//! A `view` row prints its status. A `do` row that asks for a confirm prompts on a terminal (a
//! `Twice` row twice) unless `--yes` is given; with no terminal and no `--yes` it is refused. Each
//! `do` run that was confirmed is one line on the operator audit log (`hub_core::audit`, `via:
//! cli`); one declined or refused for want of a confirm ran nothing and writes none.
//!
//! Exit 0 on success, 1 when the row refused or its command failed (the reason on stderr), 2 on a
//! name the table does not have or a malformed argument.

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;

use hub_core::action_table::{self, Args, Confirm, Ctx, Def};
use hub_core::audit;
use hub_core::session_actions::System;

const USAGE: &str = "usage: agent-action list [record]\n       agent-action <name> --help\n       agent-action <name> [k=v ...] [--yes]";

#[derive(Debug, PartialEq)]
enum Cmd {
    List(Option<String>),
    Help(String),
    Run { name: String, args: Args, yes: bool },
}

fn parse(argv: &[String]) -> Result<Cmd, String> {
    let (first, rest) = argv.split_first().ok_or(USAGE)?;
    match first.as_str() {
        "list" if rest.len() <= 1 => return Ok(Cmd::List(rest.first().cloned())),
        "list" => return Err(USAGE.into()),
        "help" | "--help" | "-h" => return Err(USAGE.into()),
        _ => {}
    }
    let mut args = Args::new();
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "--yes" | "-y" => yes = true,
            "--help" | "-h" => return Ok(Cmd::Help(first.clone())),
            _ => {
                let (k, v) = a
                    .split_once('=')
                    .filter(|(k, _)| !k.is_empty())
                    .ok_or_else(|| format!("{first}: '{a}' is not k=v\n{USAGE}"))?;
                if args.insert(k.to_string(), v.to_string()).is_some() {
                    return Err(format!("{first}: {k} given twice"));
                }
            }
        }
    }
    Ok(Cmd::Run {
        name: first.clone(),
        args,
        yes,
    })
}

fn params(d: &Def) -> String {
    let p: Vec<String> = d
        .params
        .iter()
        .map(|p| match p.required {
            true => format!("{}=", p.name),
            false => format!("[{}=]", p.name),
        })
        .collect();
    if p.is_empty() {
        "-".into()
    } else {
        p.join(" ")
    }
}

fn confirm_word(c: Confirm) -> &'static str {
    match c {
        Confirm::No => "-",
        Confirm::Once => "once",
        Confirm::Twice => "twice",
    }
}

/// The rows on `record` (every row with none), one a line, or why there are none.
fn list(record: Option<&str>) -> Result<String, String> {
    let rows: Vec<Def> = action_table::table()
        .into_iter()
        .filter(|d| record.is_none_or(|r| d.on.name() == r))
        .collect();
    if rows.is_empty() {
        let mut records: Vec<String> = action_table::table().iter().map(|d| d.on.name()).collect();
        records.sort();
        records.dedup();
        return Err(format!(
            "no record {}: the records are {}",
            record.unwrap_or(""),
            records.join(", ")
        ));
    }
    let mut out = vec![format!(
        "{:<16} {:<8} {:<5} {:<8} {:<26} {}",
        "NAME", "RECORD", "KIND", "CONFIRM", "PARAMS", "DOES"
    )];
    out.extend(rows.iter().map(|d| {
        format!(
            "{:<16} {:<8} {:<5} {:<8} {:<26} {}",
            d.name,
            d.on.name(),
            d.kind(),
            confirm_word(d.confirm),
            params(d),
            d.describe
        )
    }));
    Ok(out.join("\n"))
}

fn help(d: &Def) -> String {
    let mut out = vec![
        format!(
            "{} ({} on {}): {}",
            d.name,
            d.kind(),
            d.on.name(),
            d.describe
        ),
        format!("usage: agent-action {} {}", d.name, params(d)),
    ];
    if d.confirm != Confirm::No {
        out.push(format!(
            "asks for a confirm ({}); --yes gives it",
            confirm_word(d.confirm)
        ));
    }
    if !d.cli.is_empty() {
        out.push(format!("stands for: {}", d.cli.join(", ")));
    }
    out.join("\n")
}

/// Ask on the terminal: one prompt, a second for a `Twice` row. False on anything but y or yes.
fn ask(d: &Def) -> bool {
    let mut prompts = vec![format!("{}: {}? [y/N] ", d.label, d.describe)];
    if d.confirm == Confirm::Twice {
        prompts.push(format!(
            "{} cannot be picked back up. Really {}? [y/N] ",
            d.name, d.name
        ));
    }
    let stdin = std::io::stdin();
    prompts.iter().all(|p| {
        eprint!("{p}");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        stdin.lock().read_line(&mut line).is_ok()
            && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    })
}

/// One audit line for a `do` row that ran. A row refused before it ran (no confirm) writes none.
fn audit(def: &Def, args: &Args, r: &Result<String, String>) {
    let target = args.get("target").map_or("", String::as_str);
    let to: serde_json::Map<String, serde_json::Value> = args
        .iter()
        .filter(|(k, _)| k.as_str() != "target")
        .map(|(k, v)| (k.clone(), v.clone().into()))
        .collect();
    audit::record(
        &audit::Entry::new(
            &audit::local_actor(),
            &action_table::audit_action(def),
            target,
            "cli",
        )
        .to(to.into())
        .outcome_of(r),
    );
}

/// Print `r` (stdout on success, stderr on failure) and exit 0 or `fail`.
fn report(r: Result<String, String>, fail: u8) -> ExitCode {
    match r {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("agent-action: {e}");
            ExitCode::from(fail)
        }
    }
}

fn run(name: &str, args: &Args, yes: bool) -> ExitCode {
    let Some(def) = action_table::find(name) else {
        return report(
            Err(format!(
                "no action {name} (agent-action list shows the rows)"
            )),
            2,
        );
    };
    let confirmed = def.confirm == Confirm::No
        || yes
        || (std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && ask(&def));
    let r = action_table::run(&def, args, confirmed, &Ctx::new(&System)).map_err(String::from);
    if !def.is_view() && confirmed {
        audit(&def, args, &r);
    }
    report(r, 1)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match parse(&argv) {
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
        Ok(Cmd::List(record)) => report(list(record.as_deref()), 2),
        Ok(Cmd::Help(name)) => match action_table::find(&name) {
            Some(d) => report(Ok(help(&d)), 1),
            None => run(&name, &Args::new(), false),
        },
        Ok(Cmd::Run { name, args, yes }) => run(&name, &args, yes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_run_takes_k_equals_v_params_and_yes() {
        assert_eq!(
            parse(&v(&["move", "target=lab/x:1", "account=a=b", "--yes"])).unwrap(),
            Cmd::Run {
                name: "move".into(),
                args: Args::from([
                    ("target".into(), "lab/x:1".into()),
                    ("account".into(), "a=b".into())
                ]),
                yes: true
            }
        );
        assert_eq!(
            parse(&v(&["intake"])).unwrap(),
            Cmd::Run {
                name: "intake".into(),
                args: Args::new(),
                yes: false
            }
        );
    }

    #[test]
    fn a_bare_word_a_repeated_key_or_no_args_is_refused() {
        assert!(parse(&v(&["park", "lab/x:1"]))
            .unwrap_err()
            .contains("is not k=v"));
        assert!(parse(&v(&["park", "=x"])).is_err());
        assert!(parse(&v(&["park", "target=a", "target=b"]))
            .unwrap_err()
            .contains("given twice"));
        assert!(parse(&[]).is_err());
        assert!(parse(&v(&["list", "a", "b"])).is_err());
    }

    #[test]
    fn list_and_help_name_the_rows() {
        assert_eq!(parse(&v(&["list"])).unwrap(), Cmd::List(None));
        assert_eq!(
            parse(&v(&["park", "--help"])).unwrap(),
            Cmd::Help("park".into())
        );
        let all = list(None).unwrap();
        assert!(all
            .lines()
            .any(|l| l.starts_with("intake ") && l.contains(" view ")));
        assert!(all
            .lines()
            .any(|l| l.starts_with("park ") && l.contains("target=")));
        let intake = list(Some("intake")).unwrap();
        // The header, then the intake view and the review's rows.
        let rows = action_table::table()
            .iter()
            .filter(|d| matches!(d.on, action_table::Record::Intake))
            .count();
        assert!(
            rows > 1,
            "the intake record has its view and the review's rows"
        );
        assert_eq!(intake.lines().count(), 1 + rows, "{intake}");
        assert!(
            intake.lines().any(|l| l.starts_with("intake-apply ")),
            "{intake}"
        );
        assert!(list(Some("nope")).unwrap_err().contains("the records are"));
        let h = help(&action_table::find("stop").unwrap());
        assert!(h.contains("usage: agent-action stop target="), "{h}");
        assert!(h.contains("asks for a confirm (twice)"), "{h}");
    }
}
