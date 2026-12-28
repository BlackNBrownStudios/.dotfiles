//! `agent-core settings [--as NAME] <verb> ARGS`: the settings layer ([`agent_core::settings`]) for
//! bash, which calls it by name on PATH (`agent-core settings get KEY`). Each verb prints its answer
//! and exits with its code; an error line goes to stderr
//! behind NAME, else `agent-core`. A missing argument is empty, as a bash function reads one. Past the
//! readers: `shell` (shell lines a caller evals: the paths, the conf env names a read must see,
//! SETTINGS_AGENT_ENV), `lines [GROUP] [--why]` (every list line in one call), `meta KEY FIELD`,
//! `conf-meta CONF FIELD` and `path-of FILE DOTPATH`, for the `settings` CLI.

use super::usage;
use crate::stdin;
use agent_core::settings::{self, Paths, Settings};
use std::io::Write;
use std::path::Path;

/// Days after which a standing override reads as stale; SETTINGS_STALE_DAYS (a test's) overrides it.
const STALE_DAYS: f64 = 14.0; // mechanism: the store judging its own overrides, moved from settings.sh unchanged

/// SETTINGS_STALE_DAYS when set, else STALE_DAYS; Err when it is set and not a number.
fn stale_days() -> Result<f64, &'static str> {
    std::env::var("SETTINGS_STALE_DAYS").map_or(Ok(STALE_DAYS), |v| {
        v.parse().map_err(|_| "SETTINGS_STALE_DAYS is not a number")
    })
}

/// What a verb answers: the bytes it prints, the error line it says on stderr, its exit.
struct Answer {
    text: String,
    err: Option<String>,
    rc: i32,
}

impl Answer {
    fn text(text: impl Into<String>) -> Self {
        Answer {
            text: text.into(),
            err: None,
            rc: 0,
        }
    }
    /// Exit 0 when `ok`, 1 when not, nothing printed (a bash test function).
    fn code(ok: bool) -> Self {
        Answer {
            text: String::new(),
            err: None,
            rc: i32::from(!ok),
        }
    }
    fn fail(e: impl Into<String>) -> Self {
        Answer {
            text: String::new(),
            err: Some(e.into()),
            rc: 1,
        }
    }
    /// The text, or the error said and exit 1.
    fn printed(r: Result<String, String>) -> Self {
        r.map_or_else(Answer::fail, Answer::text)
    }
    /// The text, or exit 1 with nothing printed.
    fn some(v: Option<String>) -> Self {
        v.map_or_else(|| Answer::code(false), Answer::text)
    }
    /// A refusal: exit 1 printing why, exit 0 printing nothing when there is none.
    fn refused(why: Option<String>) -> Self {
        why.map_or_else(
            || Answer::code(true),
            |w| Answer {
                text: format!("{w}\n"),
                err: None,
                rc: 1,
            },
        )
    }
    fn usage(msg: &str) -> Self {
        Answer {
            text: String::new(),
            err: None,
            rc: usage(msg),
        }
    }
}

/// Print an answer, a closed stdout pipe ignored (`agent-core settings keys | head -1`); its exit.
fn emit(a: Answer, tool: &str) -> i32 {
    let _ = std::io::stdout().lock().write_all(a.text.as_bytes());
    if let Some(e) = a.err {
        settings::say(tool, &e);
    }
    a.rc
}

/// Argument `i`, empty when missing, as a bash function reads one.
fn arg(rest: &[String], i: usize) -> &str {
    rest.get(i).map_or("", String::as_str)
}

/// An env name a shell may export.
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == b'_')
        && b.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

/// A clock argument as awk's `-v now=` reads one: the number it starts with, 0 when none.
fn clock(a: &str, paths: &Paths) -> f64 {
    if a.is_empty() {
        return paths.now as f64;
    }
    a.trim().parse().unwrap_or(0.0)
}

pub fn run(args: &[String]) -> i32 {
    let (tool, args) = match args {
        [flag, name, rest @ ..] if flag == "--as" => (name.as_str(), rest),
        _ => ("agent-core", args),
    };
    let Some((verb, rest)) = args.split_first() else {
        return usage("settings: no verb");
    };
    let repo = crate::front::local()
        .map(|l| settings::checkout(&l))
        .unwrap_or_default();
    let paths = Paths::from_env(&repo);
    // the registry read, or the line naming it: a verb that needs it says so and fails; the rest
    // answer from an empty registry
    let load = || Settings::load(paths.clone());
    let a = match verb.as_str() {
        "keys" | "has-row" | "covers" | "window-max-days" | "needs-end" | "overrides"
        | "orphans" | "json-overlay" | "kpi-lines" | "lines" => match load() {
            Ok(s) => ready(&s, verb, rest, &paths, tool),
            Err(e) => Answer::fail(e),
        },
        "ready" | "get" | "require" => loaded(load(), verb, rest),
        v => quiet(v, rest, &paths).unwrap_or_else(|| plain(v, rest, &paths)),
    };
    emit(a, tool)
}

/// `ready`, `get` and `require`: the registry read or the error it gives.
fn loaded(s: Result<Settings, String>, verb: &str, rest: &[String]) -> Answer {
    let key = arg(rest, 0);
    match verb {
        "ready" => s.map_or_else(Answer::fail, |_| Answer::code(true)),
        // get says its error and still exits 0, as the bash reader did
        "get" => match s.and_then(|s| s.get(key)) {
            Ok(v) => Answer::text(v),
            Err(e) => Answer {
                rc: 0,
                ..Answer::fail(e)
            },
        },
        _ => s.and_then(|s| s.require(key)).map_or_else(
            |e| {
                if e.ends_with(&format!("no readable value for {key}")) {
                    Answer::fail(e)
                } else {
                    Answer::fail(format!("{e}\nno readable value for {key}"))
                }
            },
            Answer::text,
        ),
    }
}

/// A verb that reads the registry and answers from an empty one when it cannot be read; None for a
/// verb that is not one.
fn quiet(verb: &str, rest: &[String], paths: &Paths) -> Option<Answer> {
    let a = |i| arg(rest, i);
    let s = || Settings::load(paths.clone()).unwrap_or_else(|_| Settings::empty(paths.clone()));
    Some(match verb {
        "shell" => {
            let s = s();
            let envs: Vec<&str> = s.conf_envs().into_iter().filter(|e| env_name(e)).collect();
            Answer::text(format!(
                "SETTINGS_OVERRIDES={}\nSETTINGS_HISTORY={}\n_SETTINGS_ENVS={}\nSETTINGS_AGENT_ENV={}\nSETTINGS_STALE_DAYS={}\n",
                crate::quoted(&paths.overrides.display().to_string()),
                crate::quoted(&paths.history().display().to_string()),
                crate::quoted(&envs.join(" ")),
                crate::quoted(&settings::AGENT_ENV.join(" ")),
                stale_days().unwrap_or(STALE_DAYS)
            ))
        }
        "has" => Answer::code(s().has(a(0))),
        "locked" => Answer::code(s().locked(a(0))),
        "refusal" => Answer::refused(s().refusal(a(0), a(1))),
        "check" => Answer::refused(s().check(a(0), a(1)).err()),
        "row-ok" => Answer::code(s().row_ok(a(0), a(1), a(2), a(3))),
        "conf-file" => Answer::text(s().conf_file(a(0)).unwrap_or_default()),
        "conf-path" => Answer::text(s().conf_path(a(0), a(1))),
        "conf-name" => Answer::text(s().conf_name(a(0))),
        "conf-key" => Answer::text(s().conf_key(a(0), a(1))),
        "default" => Answer::text(s().default_text(a(0))),
        "source" => Answer::text(
            s().source(a(0))
                .map_or_else(String::new, |v| format!("{v}\n")),
        ),
        "override" => Answer::printed(s().override_of(a(0)).map(Option::unwrap_or_default)),
        "why" => Answer::some(s().why(a(0))),
        "runner-enabled" => {
            let conf = if a(1).is_empty() { "/dev/null" } else { a(1) };
            Answer::text(s().runner_enabled(a(0), Path::new(conf)))
        }
        "hook-mode" => Answer::text(format!("{}\n", s().hook_mode(a(0)))),
        "meta" => Answer::some(s().meta(a(0), a(1))),
        "conf-meta" => match s().conf_meta(a(0), a(1)) {
            Some(v) => Answer::text(v),
            None => {
                Answer::usage("settings conf-meta: FIELD is form, dir, env, path, file or prefix")
            }
        },
        _ => return None,
    })
}

/// A verb that does not read the registry.
fn plain(verb: &str, rest: &[String], paths: &Paths) -> Answer {
    let a = |i| arg(rest, i);
    let line = |v: String| format!("{v}\n");
    match verb {
        "now" => Answer::text(paths.now.to_string()),
        "paths" => Answer::text(format!(
            "{}\n{}\n",
            paths.overrides.display(),
            paths.history().display()
        )),
        "agent-session" => Answer::some(settings::agent_session()),
        "stale" => {
            let Ok(text) = std::fs::read_to_string(&paths.overrides) else {
                return Answer::text("");
            };
            match stale_days() {
                Ok(max) => Answer::text(settings::stale(&text, clock(a(0), paths), max)),
                Err(e) => Answer::fail(e),
            }
        }
        "conf-enabled" => Answer::text(
            settings::conf_enabled_line(Path::new(a(0))).map_or_else(String::new, line),
        ),
        "live-rows" => Answer::text(settings::live_rows(&stdin(), clock(a(0), paths))),
        "log" => Answer::printed(
            settings::log(paths, a(0), a(1), a(2), a(3), a(4), a(5)).map(|()| String::new()),
        ),
        "path-of" => Answer::printed(settings::path_of_file(Path::new(a(0)), a(1)).map(line)),
        v => Answer::usage(&format!("settings: unknown verb '{v}'")),
    }
}

/// A verb that needs the registry read.
fn ready(s: &Settings, verb: &str, rest: &[String], paths: &Paths, tool: &str) -> Answer {
    let a = |i| arg(rest, i);
    match verb {
        "keys" => Answer::text(
            s.keys(a(0))
                .iter()
                .map(|k| format!("{k}\n"))
                .collect::<String>(),
        ),
        "has-row" => Answer::code(s.has_row(a(0))),
        "covers" => Answer::code(s.covers(a(0))),
        "window-max-days" => Answer::text(s.window_max_days()),
        // needs-end KEY VALUE: why a standing set is refused, or nothing
        "needs-end" => Answer::text(s.needs_end(a(0), a(1)).unwrap_or_default()),
        "overrides" => Answer::printed(
            s.overrides(a(0))
                .map(|rows| rows.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect()),
        ),
        "orphans" => Answer::text(std::fs::read_to_string(&paths.overrides).map_or_else(
            |_| String::new(),
            |text| s.orphans(&text, clock(a(0), paths)),
        )),
        "json-overlay" => Answer::printed(s.json_overlay(a(0), Path::new(a(1)))),
        "kpi-lines" => Answer::printed(s.kpi_lines(Path::new(a(0)))),
        // lines [GROUP] [--why]: every list line of GROUP, exit 1 when a value is unreadable
        _ => {
            let why = rest.iter().any(|a| a == "--why");
            let group = rest
                .iter()
                .find(|a| *a != "--why")
                .map_or("", String::as_str);
            let mut all = true;
            let mut text = String::new();
            for k in s.keys(group) {
                let (line, ok) = s.list_line(k, why, tool);
                all &= ok;
                text.push_str(&line);
                text.push('\n');
            }
            Answer {
                rc: i32::from(!all),
                ..Answer::text(text)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        assert_eq!(code(&[]), crate::EX_USAGE);
        assert_eq!(code(&["--as", "x"]), crate::EX_USAGE);
        assert_eq!(code(&["set", "a"]), crate::EX_USAGE);
    }

    #[test]
    fn a_shell_word_survives_its_quotes_and_an_env_name_is_checked() {
        assert_eq!(crate::quoted("a b"), "'a b'");
        assert_eq!(crate::quoted("it's"), r"'it'\''s'");
        assert!(super::env_name("CLAUDE_ACCT_PACE_CONF"));
        assert!(!super::env_name("a; rm") && !super::env_name("") && !super::env_name("1A"));
    }

    /// `conf-enabled CONF`, the verb behind `agentctl enable` and `disable`: the ENABLED value it
    /// reads back, quotes and spaces dropped, empty for a conf with no such line or no file.
    #[test]
    fn conf_enabled_reads_back_the_enabled_line() {
        let d = std::env::temp_dir().join(format!("settings-conf-enabled.{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let paths = agent_core::settings::Paths {
            registry: d.join("settings.json"),
            overrides: d.join("overrides"),
            repo: d.clone(),
            now: 0,
        };
        let read = |body: Option<&str>| {
            let conf = d.join("runner.conf");
            let _ = std::fs::remove_file(&conf);
            if let Some(b) = body {
                std::fs::write(&conf, b).unwrap();
            }
            let rest = [conf.display().to_string()];
            let a = super::plain("conf-enabled", &rest, &paths);
            assert_eq!((a.rc, a.err.as_deref()), (0, None));
            a.text
        };
        assert_eq!(read(Some("NAME=x\nENABLED=no\n")), "no\n");
        assert_eq!(read(Some("ENABLED=\"yes\"\nENABLED=no\n")), "yes\n");
        assert_eq!(read(Some("ENABLED=' no '\n")), "no\n");
        assert_eq!(read(Some("NAME=x\n")), "");
        assert_eq!(read(None), "");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
