//! `kblab`: the one front door. `kblab <noun> <verb> [target] [key=value ...]` runs an action
//! table row (`hub_core::action_table`, the controls the hub TUI and agent-web run too) or a verb
//! another tool still owns, from one tree (`tree.rs`) that help and zsh completion are generated
//! from. The grammar: `~/.local/src/docs/cli.md`.
//!
//! A row that asks for a confirm prompts on a terminal (a `Twice` row twice) unless `--yes` is
//! given; with no terminal and no `--yes` it is refused. Each `do` row run that was confirmed is
//! one line on the operator audit log (`hub_core::audit`, `via: cli`); one declined or refused for
//! want of a confirm ran nothing and writes none.
//!
//! Exit 0 on success, 1 when the row refused or its command failed (the reason on stderr), 2 on a
//! word the tree does not have or a malformed argument. A backend verb exits as its tool does.

mod tree;

use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

use hub_core::action_table::{self, Args, Confirm, Ctx, Def};
use hub_core::audit;
use hub_core::session_actions::System;

use tree::{Leaf, Tree};

/// What follows `kblab <noun> <verb>` for a row, parsed.
#[derive(Debug, Default, PartialEq)]
struct Call {
    args: Args,
    yes: bool,
    json: bool,
    dry_run: bool,
    help: bool,
}

/// A row's words: flags, `key=value`, and one bare word as `target` when the row takes one.
fn parse(def: &Def, words: &[String]) -> Result<Call, String> {
    let takes_target = def.params.iter().any(|p| p.name == "target");
    let mut c = Call::default();
    for a in words {
        match a.as_str() {
            "--yes" | "-y" => c.yes = true,
            "--json" => c.json = true,
            "--dry-run" => c.dry_run = true,
            "--help" | "-h" => c.help = true,
            _ => {
                let (k, v) = match a.split_once('=').filter(|(k, _)| !k.is_empty()) {
                    Some(kv) => kv,
                    None if takes_target && !a.starts_with('-') => ("target", a.as_str()),
                    None => return Err(format!("'{a}' is not key=value")),
                };
                if c.args.insert(k.to_string(), v.to_string()).is_some() {
                    return Err(format!("{k} given twice"));
                }
            }
        }
    }
    Ok(c)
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

/// `--json`: the row, whether it ran, and its output or error, one object.
fn as_json(def: &Def, r: &Result<String, String>) -> String {
    let mut o = serde_json::Map::new();
    o.insert("action".into(), def.name.into());
    o.insert("ok".into(), r.is_ok().into());
    match r {
        Ok(out) => o.insert("output".into(), out.as_str().into()),
        Err(e) => o.insert("error".into(), e.as_str().into()),
    };
    serde_json::Value::Object(o).to_string()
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
            eprintln!("kblab: {e}");
            ExitCode::from(fail)
        }
    }
}

fn run_row(def: &Def, words: &[String], at: &str) -> ExitCode {
    let c = match parse(def, words) {
        Ok(c) => c,
        Err(e) => return report(Err(format!("{at}: {e}")), 2),
    };
    if c.dry_run {
        let args: Vec<String> = c.args.iter().map(|(k, v)| format!("{k}={v}")).collect();
        return report(
            Ok(
                format!("would run action row {} {}", def.name, args.join(" "))
                    .trim_end()
                    .to_string(),
            ),
            1,
        );
    }
    let confirmed = def.confirm == Confirm::No
        || c.yes
        || (std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && ask(def));
    let r = action_table::run(def, &c.args, confirmed, &Ctx::new(&System)).map_err(String::from);
    if !def.is_view() && confirmed {
        audit(def, &c.args, &r);
    }
    if c.json {
        let ok = r.is_ok();
        println!("{}", as_json(def, &r));
        return if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }
    report(r, 1)
}

fn run_backend(b: &tree::Backend, words: &[String]) -> ExitCode {
    if words.iter().any(|w| w == "--dry-run") {
        let rest: Vec<&str> = words
            .iter()
            .map(String::as_str)
            .filter(|w| *w != "--dry-run")
            .collect();
        let argv = [&[b.bin][..], b.argv, &rest].concat();
        return report(Ok(format!("would run {}", argv.join(" "))), 1);
    }
    let e = Command::new(b.bin).args(b.argv).args(words).exec();
    report(Err(format!("{}: {e}", b.bin)), 1)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let t = Tree::build();
    let first = argv.first().map(String::as_str).unwrap_or("help");
    match first {
        "help" | "--help" | "-h" => return report(Ok(tree::help(&t)), 1),
        "--version" | "-V" => return report(Ok(format!("kblab {}", env!("CARGO_PKG_VERSION"))), 1),
        "completion" => {
            return match argv.get(1).map(String::as_str) {
                Some("zsh") if argv.len() == 2 => {
                    print!("{}", tree::zsh(&t));
                    ExitCode::SUCCESS
                }
                _ => report(Err("usage: kblab completion zsh".into()), 2),
            }
        }
        _ => {}
    }
    let Some(noun) = t.noun(first) else {
        return report(
            Err(format!(
                "no noun {first}; the nouns are: {}",
                t.words().join(" ")
            )),
            2,
        );
    };
    let word = argv.get(1).map(String::as_str).unwrap_or("help");
    if matches!(word, "help" | "--help" | "-h") {
        return report(Ok(tree::noun_help(noun)), 1);
    }
    let Some(verb) = noun.verb(word) else {
        return report(
            Err(format!(
                "{first} has no verb {word}; its verbs are: {}",
                noun.words().join(" ")
            )),
            2,
        );
    };
    let rest = &argv[2..];
    if rest.iter().any(|w| w == "--help" || w == "-h") {
        return report(Ok(tree::verb_help(noun, verb)), 1);
    }
    match &verb.leaf {
        Leaf::Row(def) => run_row(def, rest, &format!("{first} {word}")),
        Leaf::Backend(b) => run_backend(b, rest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_row_takes_a_bare_target_key_values_and_flags() {
        let stop = action_table::find("stop").unwrap();
        let c = parse(&stop, &v(&["lab/x:1", "account=a=b", "--yes", "--json"])).unwrap();
        assert_eq!(
            c.args,
            Args::from([
                ("target".into(), "lab/x:1".into()),
                ("account".into(), "a=b".into())
            ])
        );
        assert!(c.yes && c.json && !c.dry_run);
        assert_eq!(
            parse(&stop, &v(&["target=lab/x:1"])).unwrap().args,
            Args::from([("target".into(), "lab/x:1".into())])
        );
    }

    #[test]
    fn a_stray_word_a_repeated_key_or_an_empty_key_is_refused() {
        let stop = action_table::find("stop").unwrap();
        assert!(parse(&stop, &v(&["a", "b"]))
            .unwrap_err()
            .contains("target given twice"));
        assert!(parse(&stop, &v(&["=x"])).is_err());
        assert!(parse(&stop, &v(&["--nope"]))
            .unwrap_err()
            .contains("is not key=value"));
        let flush = action_table::find("flush").unwrap();
        assert!(
            !flush.params.iter().any(|p| p.name == "target"),
            "flush takes no target"
        );
        assert!(parse(&flush, &v(&["word"]))
            .unwrap_err()
            .contains("is not key=value"));
    }

    #[test]
    fn json_wraps_the_output_or_the_error() {
        let flush = action_table::find("flush").unwrap();
        let ok: serde_json::Value =
            serde_json::from_str(&as_json(&flush, &Ok("done".into()))).unwrap();
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["output"], "done");
        let bad: serde_json::Value =
            serde_json::from_str(&as_json(&flush, &Err("no".into()))).unwrap();
        assert_eq!(bad["ok"], false);
        assert_eq!(bad["error"], "no");
        assert_eq!(bad["action"], "flush");
    }
}
