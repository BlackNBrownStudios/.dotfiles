//! `kblab`: the one front door. `kblab <noun> <verb> [target] [key=value ...]` runs an action
//! table row (`hub_core::action_table`) or a verb another tool still owns, from one tree
//! (`tree.rs`) that help and zsh completion are generated from. The grammar, exits, confirm and
//! audit rules: `~/.local/src/docs/cli.md`.

mod fleet;
mod tree;

use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

use hub_core::action_table::{self, Args, Confirm, Ctx, Def};
use hub_core::audit;
use hub_core::session_actions::System;

use tree::{Json, Leaf, Tree};

/// What follows `kblab <noun> <verb>` for a row, parsed.
#[derive(Debug, Default, PartialEq)]
struct Call {
    args: Args,
    yes: bool,
    json: bool,
    dry_run: bool,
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
            _ => {
                let (k, v) = match a.split_once('=').filter(|(k, _)| !k.is_empty()) {
                    Some(kv) => kv,
                    None if takes_target && !a.starts_with(['-', '=']) => ("target", a.as_str()),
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
    match r {
        Ok(out) => serde_json::json!({"action": def.name, "ok": true, "output": out}),
        Err(e) => serde_json::json!({"action": def.name, "ok": false, "error": e}),
    }
    .to_string()
}

/// Print `out` on stdout and exit 0.
fn say(out: &str) -> ExitCode {
    if !out.is_empty() {
        println!("{out}");
    }
    ExitCode::SUCCESS
}

/// Print `e` on stderr and exit `code`.
fn die(e: &str, code: u8) -> ExitCode {
    eprintln!("kblab: {e}");
    ExitCode::from(code)
}

fn run_row(def: &Def, words: &[String], at: &str) -> ExitCode {
    let c = match parse(def, words) {
        Ok(c) => c,
        Err(e) => return die(&format!("{at}: {e}"), 2),
    };
    if c.dry_run {
        let line: Vec<String> = ["would run action row".into(), def.name.into()]
            .into_iter()
            .chain(c.args.iter().map(|(k, v)| format!("{k}={v}")))
            .collect();
        return say(&line.join(" "));
    }
    let confirmed = def.confirm == Confirm::No
        || c.yes
        || (std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && ask(def));
    let r = action_table::run(def, &c.args, confirmed, &Ctx::new(&System)).map_err(String::from);
    if !def.is_view() && confirmed {
        audit(def, &c.args, &r);
    }
    if c.json {
        println!("{}", as_json(def, &r));
        return ExitCode::from(u8::from(r.is_err()));
    }
    match r {
        Ok(out) => say(&out),
        Err(e) => die(&e, 1),
    }
}

/// The argv a backend leaf runs for `words`, `--dry-run` left out, with its `--json` applied
/// (`Json`); Err is a `--json` on a read that has none yet.
fn backend_argv(b: &tree::Backend, words: &[String], at: &str) -> Result<Vec<String>, String> {
    let json = words.iter().any(|w| w == "--json");
    let (head, drop_json) = match b.json {
        Json::Gap if json => {
            return Err(format!(
                "{at} has no --json yet: {} prints none (a gap, kblab gaps)",
                b.bin
            ))
        }
        Json::Swap(argv) if json => (argv, true),
        _ => (b.argv, false),
    };
    Ok(head
        .iter()
        .map(|s| s.to_string())
        .chain(
            words
                .iter()
                .filter(|w| *w != "--dry-run" && !(drop_json && *w == "--json"))
                .cloned(),
        )
        .collect())
}

fn run_backend(b: &tree::Backend, words: &[String], at: &str) -> ExitCode {
    let argv = match backend_argv(b, words, at) {
        Ok(a) => a,
        Err(e) => return die(&e, 2),
    };
    if words.iter().any(|w| w == "--dry-run") {
        return say(format!("would run {} {}", b.bin, argv.join(" ")).trim_end());
    }
    let e = Command::new(b.bin).args(&argv).exec();
    die(&format!("{}: {e}", b.bin), 1)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let t = Tree::build();
    let first = argv.first().map(String::as_str).unwrap_or("help");
    match first {
        "help" | "--help" | "-h" => return say(&tree::help(&t)),
        "--version" | "-V" => return say(&format!("kblab {}", env!("CARGO_PKG_VERSION"))),
        "gaps" => {
            return match argv.get(1).map(String::as_str) {
                None => say(&tree::gaps(&t, false)),
                Some("--json") if argv.len() == 2 => say(&tree::gaps(&t, true)),
                _ => die("usage: kblab gaps [--json]", 2),
            }
        }
        "completion" => {
            return match argv.get(1).map(String::as_str) {
                Some("zsh") if argv.len() == 2 => {
                    print!("{}", tree::zsh(&t));
                    ExitCode::SUCCESS
                }
                _ => die("usage: kblab completion zsh", 2),
            }
        }
        _ => {}
    }
    let Some(noun) = t.noun(first) else {
        let nouns = t.words().join(" ");
        return die(&format!("no noun {first}; the nouns are: {nouns}"), 2);
    };
    let word = argv.get(1).map(String::as_str).unwrap_or("help");
    if matches!(word, "help" | "--help" | "-h") {
        return say(&tree::noun_help(noun));
    }
    let Some(verb) = noun.verb(word) else {
        let verbs = noun.words().join(" ");
        return die(
            &format!("{first} has no verb {word}; its verbs are: {verbs}"),
            2,
        );
    };
    let rest = &argv[2..];
    if rest.iter().any(|w| w == "--help" || w == "-h") {
        return say(&tree::verb_help(noun, verb));
    }
    match &verb.leaf {
        Leaf::Row(def) => run_row(def, rest, &format!("{first} {word}")),
        Leaf::Backend(b) => run_backend(b, rest, &format!("{first} {word}")),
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
    fn a_backend_applies_its_json_and_leaves_out_dry_run() {
        let t = Tree::build();
        let leaf = |n: &str, w: &str| match &t.noun(n).unwrap().verb(w).unwrap().leaf {
            Leaf::Backend(b) => *b,
            Leaf::Row(_) => panic!("{n} {w} is a row"),
        };
        let day = leaf("day", "show");
        assert_eq!(
            backend_argv(day, &v(&["--date", "D", "--json", "--dry-run"]), "day show").unwrap(),
            v(&["json", "--date", "D"])
        );
        assert_eq!(
            backend_argv(day, &v(&["--date", "D"]), "day show").unwrap(),
            v(&["show", "--date", "D"])
        );
        let item = leaf("item", "show");
        assert_eq!(
            backend_argv(item, &v(&["x", "--json"]), "item show").unwrap(),
            v(&["show", "x", "--json"])
        );
        let hold = leaf("hold", "list");
        assert!(backend_argv(hold, &v(&["--json"]), "hold list")
            .unwrap_err()
            .contains("hold list has no --json yet"));
        assert_eq!(
            backend_argv(hold, &v(&[]), "hold list").unwrap(),
            v(&["list"])
        );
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
