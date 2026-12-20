//! `agent-core settings [--as NAME] <verb> ARGS`: the settings layer ([`agent_core::settings`]), one
//! verb for each function of `.local/lib/settings.sh`, which is a one-line wrapper over it (the verb
//! is the function's name less `settings_`, `_` as `-`). Each prints the bytes and exits the code the
//! bash body did, held by tests/fixtures/settings-answers.jsonl; an error line goes to stderr behind
//! NAME (settings.sh passes its caller's `${0##*/}`), else `agent-core`. A missing argument is empty,
//! as a bash function reads one. Verbs past the bash ones, for the `settings` CLI and settings.sh's
//! own load: `shell` (the shell lines settings.sh evals once: the paths settings_paths sets, the
//! conf env names a read must see, SETTINGS_AGENT_ENV), `lines [GROUP] [--why]` (every list line in one call), `meta KEY FIELD`,
//! `conf-meta CONF FIELD` and `path-of FILE DOTPATH`.

use super::usage;
use agent_core::settings::{self, Paths, Settings};
use std::io::{Read, Write};
use std::path::Path;

/// Write to stdout, a closed pipe ignored (`settings_keys | head -1`).
fn out(s: &str) {
    let _ = std::io::stdout().write_all(s.as_bytes());
}

fn stdin() -> String {
    let mut t = String::new();
    let _ = std::io::stdin().read_to_string(&mut t);
    t
}

/// A shell word in single quotes.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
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
    let arg = |i: usize| rest.get(i).map_or("", String::as_str);
    let repo = crate::front::local()
        .map(|l| settings::checkout(&l))
        .unwrap_or_default();
    let paths = Paths::from_env(&repo);
    let say = |e: &str| settings::say(tool, e);
    // the registry read, or the line naming it: a verb that needs it says so and fails as its bash
    // function did; the rest answer from an empty one as a failed load left settings.sh's tables
    let load = || Settings::load(paths.clone());
    let quiet = || load().unwrap_or_else(|_| Settings::empty(paths.clone()));
    let rc = |ok: bool| i32::from(!ok);
    match verb.as_str() {
        "now" => {
            out(&paths.now.to_string());
            0
        }
        "paths" => {
            out(&format!(
                "{}\n{}\n{}\n",
                paths.overrides.display(),
                paths.history().display(),
                paths.hook_report().display()
            ));
            0
        }
        "shell" => {
            let s = quiet();
            let envs: Vec<&str> = s.conf_envs().into_iter().filter(|e| env_name(e)).collect();
            out(&format!(
                "SETTINGS_OVERRIDES={}\nSETTINGS_HISTORY={}\nSETTINGS_HOOK_REPORT={}\n_SETTINGS_ENVS={}\nSETTINGS_AGENT_ENV={}\n",
                quoted(&paths.overrides.display().to_string()),
                quoted(&paths.history().display().to_string()),
                quoted(&paths.hook_report().display().to_string()),
                quoted(&envs.join(" ")),
                quoted(&settings::AGENT_ENV.join(" "))
            ));
            0
        }
        "ready" => match load() {
            Ok(_) => 0,
            Err(e) => {
                say(&e);
                1
            }
        },
        "keys" | "has-row" | "covers" | "window-max-days" | "overrides" | "orphans"
        | "json-overlay" | "kpi-lines" | "lines" => match load() {
            Ok(s) => ready(&s, verb, rest, &paths, tool),
            Err(e) => {
                say(&e);
                1
            }
        },
        "get" => {
            match load().and_then(|s| s.get(arg(0))) {
                Ok(v) => out(&v),
                Err(e) => say(&e),
            }
            0
        }
        "require" => match load().and_then(|s| s.require(arg(0))) {
            Ok(v) => {
                out(&v);
                0
            }
            Err(e) => {
                let e = if e.ends_with(&format!("no readable value for {}", arg(0))) {
                    e
                } else {
                    format!("{e}\nno readable value for {}", arg(0))
                };
                say(&e);
                1
            }
        },
        "has" => rc(quiet().has(arg(0))),
        "locked" => rc(quiet().locked(arg(0))),
        "agent-session" => match settings::agent_session() {
            Some(v) => {
                out(&v);
                0
            }
            None => 1,
        },
        "refusal" => match quiet().refusal(arg(0), arg(1)) {
            Some(why) => {
                out(&format!("{why}\n"));
                1
            }
            None => 0,
        },
        "conf-file" => {
            out(&quiet().conf_file(arg(0)).unwrap_or_default());
            0
        }
        "conf-path" => {
            out(&quiet().conf_path(arg(0), arg(1)));
            0
        }
        "conf-name" => {
            out(&quiet().conf_name(arg(0)));
            0
        }
        "conf-key" => {
            out(&quiet().conf_key(arg(0), arg(1)));
            0
        }
        "default" => {
            out(&quiet().default_text(arg(0)));
            0
        }
        "check" => match quiet().check(arg(0), arg(1)) {
            Ok(()) => 0,
            Err(why) => {
                out(&format!("{why}\n"));
                1
            }
        },
        "row-ok" => rc(quiet().row_ok(arg(0), arg(1), arg(2), arg(3))),
        "source" => {
            if let Some(src) = quiet().source(arg(0)) {
                out(&format!("{src}\n"));
            }
            0
        }
        "override" => match quiet().override_of(arg(0)) {
            Ok(v) => {
                out(&v.unwrap_or_default());
                0
            }
            Err(e) => {
                say(&e);
                1
            }
        },
        "stale" => {
            let Ok(text) = std::fs::read_to_string(&paths.overrides) else {
                return 0;
            };
            // SETTINGS_STALE_DAYS has its one home in settings.sh, which exports it to this verb
            let Some(max) = std::env::var("SETTINGS_STALE_DAYS")
                .ok()
                .and_then(|v| v.parse().ok())
            else {
                say("SETTINGS_STALE_DAYS is not set to a number (settings.sh sets it)");
                return 1;
            };
            out(&settings::stale(&text, clock(arg(0), &paths), max));
            0
        }
        "why" => match quiet().why(arg(0)) {
            Some(b) => {
                out(&b);
                0
            }
            None => 1,
        },
        "conf-enabled" => {
            if let Some(v) = settings::conf_enabled_line(Path::new(arg(0))) {
                out(&format!("{v}\n"));
            }
            0
        }
        "runner-enabled" => {
            let conf = if arg(1).is_empty() {
                "/dev/null"
            } else {
                arg(1)
            };
            out(&quiet().runner_enabled(arg(0), Path::new(conf)));
            0
        }
        "live-rows" => {
            out(&settings::live_rows(&stdin(), clock(arg(0), &paths)));
            0
        }
        "log" => match settings::log(&paths, arg(0), arg(1), arg(2), arg(3), arg(4), arg(5)) {
            Ok(()) => 0,
            Err(e) => {
                say(&e);
                1
            }
        },
        "hook-mode" => {
            out(&format!("{}\n", quiet().hook_mode(arg(0))));
            0
        }
        "hook-report" => {
            settings::hook_report(&paths, arg(0), arg(1));
            0
        }
        "meta" => match quiet().meta(arg(0), arg(1)) {
            Some(v) => {
                out(&v);
                0
            }
            None => 1,
        },
        "conf-meta" => match quiet().conf_meta(arg(0), arg(1)) {
            Some(v) => {
                out(&v);
                0
            }
            None => usage("settings conf-meta: FIELD is form, dir, env, path, file or prefix"),
        },
        "path-of" => match settings::path_of_file(Path::new(arg(0)), arg(1)) {
            Ok(q) => {
                out(&format!("{q}\n"));
                0
            }
            Err(e) => {
                say(&e);
                1
            }
        },
        v => usage(&format!("settings: unknown verb '{v}'")),
    }
}

/// A verb that needs the registry read, as settings.sh's `_settings_ready` guarded it.
fn ready(s: &Settings, verb: &str, rest: &[String], paths: &Paths, tool: &str) -> i32 {
    let arg = |i: usize| rest.get(i).map_or("", String::as_str);
    let say = |e: &str| settings::say(tool, e);
    let done = |r: Result<String, String>| match r {
        Ok(t) => {
            out(&t);
            0
        }
        Err(e) => {
            say(&e);
            1
        }
    };
    match verb {
        "keys" => {
            out(&s
                .keys(arg(0))
                .iter()
                .map(|k| format!("{k}\n"))
                .collect::<String>());
            0
        }
        "has-row" => i32::from(!s.has_row(arg(0))),
        "covers" => i32::from(!s.covers(arg(0))),
        "window-max-days" => {
            out(s.window_max_days());
            0
        }
        "overrides" => done(
            s.overrides(arg(0))
                .map(|rows| rows.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect()),
        ),
        "orphans" => match std::fs::read_to_string(&paths.overrides) {
            Ok(text) => {
                out(&s.orphans(&text, clock(arg(0), paths)));
                0
            }
            Err(_) => 0,
        },
        "json-overlay" => done(s.json_overlay(arg(0), Path::new(arg(1)))),
        "kpi-lines" => done(s.kpi_lines(Path::new(arg(0)))),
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
            out(&text);
            i32::from(!all)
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
        assert_eq!(super::quoted("a b"), "'a b'");
        assert_eq!(super::quoted("it's"), r"'it'\''s'");
        assert!(super::env_name("CLAUDE_ACCT_PACE_CONF"));
        assert!(!super::env_name("a; rm") && !super::env_name("") && !super::env_name("1A"));
    }
}
