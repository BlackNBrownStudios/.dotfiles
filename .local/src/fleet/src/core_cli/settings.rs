//! `agent-core settings <verb> ARGS`: the settings layer ([`agent_core::settings`]) for bash, which
//! calls it by name on PATH (`agent-core settings get KEY`). Each verb prints its answer and exits
//! with its code; an error line goes to stderr behind `agent-core`. A missing argument is empty, as a
//! bash function reads one. Past the readers: `shell` (shell lines a caller evals: the paths, the
//! conf env names a read must see, SETTINGS_AGENT_ENV). The `settings` CLI is fleet's `settings_cli`,
//! on the layer itself.

use super::usage;
use agent_core::settings::{self, NotHuman, Paths, Settings};
use std::io::Write;
use std::path::Path;

/// `agent-session`'s exit for a caller the process tree does not show; 2 is a usage error's.
pub(crate) const UNKNOWN_CALLER: i32 = 3; // mechanism: an exit code its callers match on

/// Days after which a standing override reads as stale; SETTINGS_STALE_DAYS (a test's) overrides it.
pub(crate) const STALE_DAYS: f64 = 14.0; // mechanism: the store judging its own overrides

/// SETTINGS_STALE_DAYS when set, else STALE_DAYS; Err when it is set and not a number.
pub(crate) fn stale_days() -> Result<f64, &'static str> {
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

/// An env name a shell may export.
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == b'_')
        && b.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("settings: no verb");
    };
    let repo = fleet_base::checkout::local()
        .map(|l| settings::checkout(&l))
        .unwrap_or_default();
    let paths = Paths::from_env(&repo);
    // the registry read, or the line naming it: a verb that needs it says so and fails; the rest
    // answer from an empty registry
    let load = || Settings::load(paths.clone());
    let a = match verb.as_str() {
        "keys" | "covers" | "overrides" => match load() {
            Ok(s) => ready(&s, verb, rest),
            Err(e) => Answer::fail(e),
        },
        "get" | "require" => loaded(load(), verb, rest),
        v => quiet(v, rest, &paths).unwrap_or_else(|| plain(v)),
    };
    emit(a, "agent-core")
}

/// `get` and `require`: the registry read or the error it gives.
fn loaded(s: Result<Settings, String>, verb: &str, rest: &[String]) -> Answer {
    let key = crate::nth(rest, 0);
    match verb {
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
    let a = |i| crate::nth(rest, i);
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
        "locked" => Answer::code(s().locked(a(0))),
        "check" => Answer::refused(s().check(a(0), a(1)).err()),
        "conf-file" => Answer::text(s().conf_file(a(0)).unwrap_or_default()),
        "conf-name" => Answer::text(s().conf_name(a(0))),
        "default" => Answer::text(s().default_text(a(0))),
        "source" => Answer::text(
            s().source(a(0))
                .map_or_else(String::new, |v| format!("{v}\n")),
        ),
        "override" => Answer::printed(s().override_of(a(0)).map(Option::unwrap_or_default)),
        "why" => Answer::some(s().why(a(0))),
        "runner-enabled" => {
            let conf = if a(1).is_empty() { "/dev/null" } else { a(1) };
            let s = Settings::load_or_empty(paths.clone());
            Answer::text(s.runner_enabled(a(0), Path::new(conf)))
        }
        _ => return None,
    })
}

/// A verb that does not read the registry.
fn plain(verb: &str) -> Answer {
    match verb {
        // Exit 0 printing the agent session, 1 for the human's own run or a unit's, UNKNOWN_CALLER for one the
        // process tree does not show. A reader that guards what only the human does passes on 1 alone.
        "agent-session" => match settings::not_the_human() {
            Some(NotHuman::Session(s)) => Answer::text(s),
            Some(NotHuman::Unknown) => Answer {
                rc: UNKNOWN_CALLER,
                ..Answer::code(false)
            },
            None => Answer::code(false),
        },
        v => Answer::usage(&format!("settings: unknown verb '{v}'")),
    }
}

/// A verb that needs the registry read.
fn ready(s: &Settings, verb: &str, rest: &[String]) -> Answer {
    let a = |i| crate::nth(rest, i);
    match verb {
        "keys" => Answer::text(
            s.keys(a(0))
                .iter()
                .map(|k| format!("{k}\n"))
                .collect::<String>(),
        ),
        "covers" => Answer::code(s.covers(a(0))),
        _ => Answer::printed(
            s.overrides(a(0))
                .map(|rows| rows.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect()),
        ),
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["set", "a"]), fleet_base::EX_USAGE);
    }

    #[test]
    fn a_shell_word_survives_its_quotes_and_an_env_name_is_checked() {
        assert_eq!(crate::quoted("a b"), "'a b'");
        assert_eq!(crate::quoted("it's"), r"'it'\''s'");
        assert!(super::env_name("CLAUDE_ACCT_PACE_CONF"));
        assert!(!super::env_name("a; rm") && !super::env_name("") && !super::env_name("1A"));
    }
}
