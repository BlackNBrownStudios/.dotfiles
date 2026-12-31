//! `kblab`: the one front door. `kblab <noun> <verb> [target] [key=value ...]` runs an action
//! table row (`hub_core::action_table`) or a verb another tool still owns, from one tree
//! (`tree.rs`) that help and zsh completion are generated from. The grammar, exits, confirm and
//! audit rules: `~/.local/src/docs/cli.md`.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses,
// and on a pub item only tests call (a bin exports nothing, so pub hides no caller).
#![warn(unused_crate_dependencies, dead_code_pub_in_binary)]

mod fleet;
mod lab;
mod tree;

use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

#[cfg(test)]
use agent_core as _; // tests/setting_human.rs
#[cfg(test)]
use fleet_base as _; // tests/*.rs run the binary through fleet_base::output
#[cfg(test)]
use fleet_tools as _; // examples/agent-core.rs
use hub_core::action_table::{self, Args, Confirm, Ctx, Def};
use hub_core::audit;
use hub_core::session_actions::{self as sa, System};

use project_map::Registry;
use tree::{Json, Leaf, Tree, TARGET};

/// What follows `kblab <noun> <verb>` for a row, parsed.
#[derive(Debug, Default, PartialEq)]
struct Call {
    args: Args,
    yes: bool,
    json: bool,
    dry_run: bool,
}

/// A row's words: flags, `key=value`, and one bare word: its `target`, or its `reason` when it takes no target.
fn parse(def: &Def, words: &[String]) -> Result<Call, String> {
    let bare = ["target", "reason"]
        .into_iter()
        .find(|n| def.params.iter().any(|p| p.name == *n));
    let mut c = Call::default();
    for a in words {
        match a.as_str() {
            "--yes" | "-y" => c.yes = true,
            "--json" => c.json = true,
            "--dry-run" => c.dry_run = true,
            _ => {
                // A reason is prose and may hold an '=' ("load=9 on razer"), so there only a param's name is a key.
                let is_key =
                    |k: &str| bare != Some("reason") || def.params.iter().any(|p| p.name == k);
                let kv = a
                    .split_once('=')
                    .filter(|(k, _)| !k.is_empty() && is_key(k));
                let (k, v) = match (kv, bare) {
                    (Some(kv), _) => kv,
                    (None, Some(name)) if !a.starts_with(['-', '=']) => (name, a.as_str()),
                    _ => return Err(format!("'{a}' is not key=value")),
                };
                if c.args.insert(k.to_string(), v.to_string()).is_some() {
                    return Err(format!("{k} given twice"));
                }
            }
        }
    }
    Ok(c)
}

/// Ask on the terminal: one prompt, a second for a `Twice` leaf. False on anything but y or yes.
fn ask(label: &str, describe: &str, name: &str, confirm: Confirm) -> bool {
    let mut prompts = vec![format!("{label}: {describe}? [y/N] ")];
    if confirm == Confirm::Twice {
        prompts.push(format!(
            "{name} cannot be picked back up. Really {name}? [y/N] "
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

/// Whether a leaf that asks for `confirm` may run: it asks for none, `--yes` gave it, or a person
/// at the terminal typed it.
fn confirmed(confirm: Confirm, yes: bool, prompt: impl FnOnce() -> bool) -> bool {
    confirm == Confirm::No
        || yes
        || (std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && prompt())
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
    let confirmed = confirmed(def.confirm, c.yes, || {
        ask(def.label, def.describe, def.name, def.confirm)
    });
    let actor = audit::local_actor();
    let ctx = Ctx::new(&System).audited(&actor, "cli");
    let r = action_table::run(def, &c.args, confirmed, &ctx).map_err(String::from);
    if c.json {
        println!("{}", as_json(def, &r));
        return ExitCode::from(u8::from(r.is_err()));
    }
    match r {
        Ok(out) => say(&out),
        Err(e) => die(&e, 1),
    }
}

/// The argv a backend leaf runs for `words`, `--dry-run` left out (and `--yes` when the leaf
/// confirms), with its `--json` applied (`Json`) and its [`TARGET`] slot filled by the first word.
/// Err is a `--json` on a read that has none yet, a missing target, or a `key=value` word of the row
/// this leaf takes the place of, before any `--`.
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
        Json::Always => (b.argv, true),
        _ => (b.argv, false),
    };
    let keys = b.row_keys();
    let row_form = |w: &&String| w.split_once('=').is_some_and(|(k, _)| keys.contains(&k));
    if let Some(w) = words.iter().take_while(|w| *w != "--").find(row_form) {
        return Err(format!(
            "{at} takes flags, and {w:?} is key=value; usage: kblab {at} {} (task text that starts so goes after --)",
            b.usage
        ));
    }
    let mut rest = words.iter().filter(|w| {
        !(*w == "--dry-run"
            || (drop_json && *w == "--json")
            || (b.confirm != Confirm::No && matches!(w.as_str(), "--yes" | "-y")))
    });
    let mut out = Vec::new();
    for w in head {
        if *w != TARGET {
            out.push(w.to_string());
            continue;
        }
        match rest.next() {
            Some(t) if !t.starts_with('-') => out.push(t.clone()),
            _ => return Err(format!("{at} needs its target first: {}", b.usage)),
        }
    }
    out.extend(rest.cloned());
    Ok(out)
}

/// The program a backend's `bin` names: a command on PATH as given, or for `<repo>:<path>` that
/// path inside the checkout project-map names for `<repo>` on this machine.
fn program(reg: Option<&Registry>, bin: &str) -> Result<String, String> {
    let Some((repo, path)) = bin.split_once(':') else {
        return Ok(bin.to_string());
    };
    let reg = reg.ok_or_else(|| format!("{bin}: no project-map to find {repo} in"))?;
    let dir = reg.checkout(repo).ok_or_else(|| {
        format!("{bin}: no checkout of {repo} on this machine (project-map paths)")
    })?;
    Ok(dir.join(path).to_string_lossy().into_owned())
}

fn run_backend(b: &tree::Backend, words: &[String], at: &str) -> ExitCode {
    let argv = match backend_argv(b, words, at) {
        Ok(a) => a,
        Err(e) => return die(&e, 2),
    };
    if words.iter().any(|w| w == "--dry-run") {
        return say(format!("would run {} {}", b.bin, argv.join(" ")).trim_end());
    }
    let yes = words.iter().any(|w| w == "--yes" || w == "-y");
    if !confirmed(b.confirm, yes, || ask(at, b.describe, at, b.confirm)) {
        return die(
            &format!("{at} asks for a confirm: run it again with --yes"),
            1,
        );
    }
    let bin = match program(Registry::load().as_ref(), b.bin) {
        Ok(p) => p,
        Err(e) => return die(&e, 1),
    };
    let e = Command::new(&bin).args(&argv).exec();
    die(&format!("{bin}: {e}"), 1)
}

fn main() -> ExitCode {
    sa::run_as_caller();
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
    fn a_bare_word_is_the_reason_of_a_row_with_no_target() {
        let hold = action_table::find("fleet-hold").unwrap();
        assert_eq!(
            parse(&hold, &v(&["paused until I confirm"])).unwrap().args,
            Args::from([("reason".into(), "paused until I confirm".into())])
        );
        for why in ["disk=95% full", "load=9 on workstation"] {
            assert_eq!(parse(&hold, &v(&[why])).unwrap().args["reason"], why);
        }
        assert_eq!(
            parse(&hold, &v(&["quote=hold the fleet", "x"]))
                .unwrap()
                .args,
            Args::from([
                ("quote".into(), "hold the fleet".into()),
                ("reason".into(), "x".into())
            ])
        );
        assert!(parse(&hold, &v(&["a", "b"]))
            .unwrap_err()
            .contains("reason given twice"));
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
    fn item_add_passes_agent_queues_flags_and_adds_no_from() {
        let t = Tree::build();
        let Leaf::Backend(add) = &t.noun("item").unwrap().verb("add").unwrap().leaf else {
            panic!("item add is the item-add row, which takes no flag")
        };
        let words = v(&[
            "--running",
            "--project",
            "agent-runtime",
            "--slug",
            "t",
            "--weight",
            "light",
            "--after",
            "outbox/x",
            "a task",
        ]);
        assert_eq!(
            backend_argv(add, &words, "item add").unwrap(),
            [v(&["add"]), words].concat()
        );
        let old = v(&["--running", "project=lab", "task=fix x"]);
        let e = backend_argv(add, &old, "item add").unwrap_err();
        assert!(e.contains("\"project=lab\" is key=value"), "{e}");
        let text = v(&["--project", "lab", "--", "task=x is misread"]);
        assert!(backend_argv(add, &text, "item add").is_ok());
        assert!(backend_argv(add, &v(&["set a=b"]), "item add").is_ok());
    }

    #[test]
    fn a_backend_fills_its_target_and_keeps_its_confirm_word() {
        let t = Tree::build();
        let leaf = |n: &str, w: &str| match &t.noun(n).unwrap().verb(w).unwrap().leaf {
            Leaf::Backend(b) => *b,
            Leaf::Row(_) => panic!("{n} {w} is a row"),
        };
        let board = leaf("board", "list");
        assert_eq!(
            backend_argv(
                board,
                &v(&["agent-runtime", "--owner", "agent"]),
                "board list"
            )
            .unwrap(),
            v(&["ptask", "agent-runtime", "list", "--owner", "agent"])
        );
        assert!(backend_argv(board, &v(&["--owner", "agent"]), "board list")
            .unwrap_err()
            .contains("board list needs its target first"));
        assert_eq!(
            backend_argv(
                leaf("board", "show"),
                &v(&["--id", "ar-1", "--json"]),
                "board show"
            )
            .unwrap(),
            v(&["board", "--json", "--id", "ar-1"])
        );
        let power = leaf("ops", "power");
        assert_eq!(
            backend_argv(
                power,
                &v(&["h", "reboot", "--yes", "--why", "w"]),
                "ops power"
            )
            .unwrap(),
            v(&["h", "reboot", "--why", "w"])
        );
        assert_eq!(
            backend_argv(leaf("item", "list"), &v(&["--yes"]), "item list").unwrap(),
            v(&["list", "--yes"]),
            "a leaf with no confirm passes --yes to its tool"
        );
    }

    #[test]
    fn a_repo_bin_runs_from_the_checkout_project_map_names() {
        let dir = std::env::temp_dir().join(format!("kblab-program-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let map = serde_json::json!({"paths": {dir.to_str().unwrap(): "home-config"}});
        let reg = Registry::parse(&map.to_string()).unwrap();
        assert_eq!(
            program(Some(&reg), "home-config:scripts/hosts/host-power.py").unwrap(),
            dir.join("scripts/hosts/host-power.py").to_str().unwrap()
        );
        assert!(program(Some(&reg), "binks-agent:x")
            .unwrap_err()
            .contains("no checkout of binks-agent"));
        assert!(program(None, "home-config:x")
            .unwrap_err()
            .contains("no project-map"));
        assert_eq!(program(None, "notes").unwrap(), "notes");
        std::fs::remove_dir_all(&dir).unwrap();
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
