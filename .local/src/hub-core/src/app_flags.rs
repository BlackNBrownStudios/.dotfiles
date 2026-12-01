//! The Apps inner tab of the Settings tab: the feature flags of the apps we run (home-config
//! `apps/<app>/flags.properties` on Forgejo master) and the one way to flip one from a page. `app-flags
//! --json` is the read and `app-flags set` the only writer; this module words the read once for the
//! agent-web tab, and checks a request against it (the app and flag are listed, the value is
//! true or false, a guarded flag carries its confirmation) before any argv is built. A flag is a
//! commit, not a live row: its rollout says whether the cluster already holds master's values.

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::reading::State;
use crate::session_actions::{argv as argv_of, Runner};

/// The CLI the page runs.
const CLI: &str = "app-flags";

/// One flag as the CLI lists it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct RawFlag {
    name: String,
    value: String,
    gates: String,
    confirm: bool,
}

/// The commit that last changed an app's flags file.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct RawCommit {
    sha: String,
    at: String,
    by: String,
    what: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct RawApp {
    app: String,
    path: String,
    commit: RawCommit,
    flags: Vec<RawFlag>,
    rollout: String,
}

/// An app whose flags live in its own admin screen: a link, not a toggle.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Link {
    pub app: String,
    pub label: String,
    pub url: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub note: Shown,
}

/// `app-flags --json`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Raw {
    repo: String,
    #[serde(rename = "ref")]
    git_ref: String,
    apps: Vec<RawApp>,
    links: Vec<Link>,
}

/// A request to flip one flag.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub app: String,
    pub name: String,
    pub value: String,
    /// The page's confirmation, for a flag that guards auth or compliance.
    #[serde(default)]
    pub confirm: bool,
}

pub fn read_raw(runner: &dyn Runner) -> Result<Raw, String> {
    let out = runner.run(&argv_of(&[CLI, "--json"]))?;
    serde_json::from_str(&out).map_err(|e| format!("app-flags --json did not parse: {e}"))
}

fn flag<'a>(r: &'a Raw, app: &str, name: &str) -> Result<&'a RawFlag, String> {
    r.apps
        .iter()
        .find(|a| a.app == app)
        .ok_or_else(|| format!("{app} has no flags.properties on {}", r.git_ref))?
        .flags
        .iter()
        .find(|f| f.name == name)
        .ok_or_else(|| format!("{app} has no flag {name}"))
}

/// The argv of `app-flags set`, after the flag is one master lists, its value now and the new one are
/// true or false, and a guarded flag has the confirmation. The CLI checks the same against the file
/// it commits to; this keeps a bad body from reaching its argv.
pub fn set_argv(r: &Raw, req: &Set) -> Result<Vec<String>, String> {
    let f = flag(r, &req.app, &req.name)?;
    if !matches!(req.value.as_str(), "true" | "false") {
        return Err(format!(
            "{} takes true or false, not '{}'",
            req.name, req.value
        ));
    }
    if !matches!(f.value.as_str(), "true" | "false") {
        return Err(format!(
            "{} is '{}', not true or false: change it by a PR",
            req.name, f.value
        ));
    }
    if f.confirm && !req.confirm {
        return Err(format!(
            "{}/{} guards auth or compliance: confirm it",
            req.app, req.name
        ));
    }
    let mut a = argv_of(&[CLI, "set", &req.app, &req.name, &req.value]);
    if f.confirm {
        a.push("--confirm".into());
    }
    Ok(a)
}

/// `app-flags set`: its line, or why it refused.
pub fn set(runner: &dyn Runner, req: &Set) -> Result<String, String> {
    let argv = set_argv(&read_raw(runner)?, req)?;
    runner.run(&argv)
}

/// One flag as the page draws it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Item {
    pub name: String,
    pub value: String,
    /// The value as a switch, when it is true or false: None is shown read-only.
    pub on: Option<bool>,
    pub gates: Shown,
    /// The flip asks to be confirmed (auth, compliance).
    pub confirm: bool,
}

/// One app's flags and where they stand.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct App {
    pub app: String,
    pub path: String,
    /// `applied`, `pending` or `unread`.
    pub rollout: String,
    pub rollout_text: Shown,
    /// `ok`, `warn` or `muted`, for the pill.
    pub level: &'static str,
    /// The commit that last changed the file: `cbfce520c, kblack0610, 2026-11-30`.
    pub commit_text: String,
    pub commit_what: Shown,
    pub items: Vec<Item>,
}

/// What the Apps group draws; `error` says so when `app-flags` could not be read.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Page {
    pub error: Option<String>,
    pub repo: String,
    pub git_ref: String,
    pub apps: Vec<App>,
    pub links: Vec<Link>,
}

fn rollout(r: &str) -> (Shown, &'static str) {
    let (text, level) = match r {
        "applied" => ("the cluster holds these values".to_string(), "ok"),
        "pending" => ("committed, not yet in the cluster".to_string(), "warn"),
        _ => (
            State::NotRead("no answer, or no flags ConfigMap".into()).words("flags"),
            "muted",
        ),
    };
    (Shown::note(&text), level)
}

pub fn page(raw: Result<Raw, String>) -> Page {
    let r = match raw {
        Ok(r) => r,
        Err(error) => {
            return Page {
                error: Some(error),
                ..Page::default()
            }
        }
    };
    let apps = r
        .apps
        .iter()
        .map(|a| {
            let (rollout_text, level) = rollout(&a.rollout);
            let c = &a.commit;
            App {
                app: a.app.clone(),
                path: a.path.clone(),
                rollout: a.rollout.clone(),
                rollout_text,
                level,
                commit_text: [c.sha.as_str(), c.by.as_str(), c.at.get(..10).unwrap_or("")]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", "),
                commit_what: Shown::note(&c.what),
                items: a
                    .flags
                    .iter()
                    .map(|f| Item {
                        name: f.name.clone(),
                        value: f.value.clone(),
                        on: match f.value.as_str() {
                            "true" => Some(true),
                            "false" => Some(false),
                            _ => None,
                        },
                        gates: Shown::note(&f.gates),
                        confirm: f.confirm,
                    })
                    .collect(),
            }
        })
        .collect();
    Page {
        error: None,
        repo: r.repo,
        git_ref: r.git_ref,
        apps,
        links: r.links,
    }
}

/// Read the flags and word the group.
pub fn read(runner: &dyn Runner) -> Page {
    page(read_raw(runner))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"repo":"o/r","ref":"master","links":[{"app":"pmp","label":"PMP","url":"https://x.test","note":"n"}],
      "apps":[{"app":"a","path":"apps/a/flags.properties","rollout":"pending",
        "commit":{"sha":"abc123def","at":"2026-11-30T16:16:57Z","by":"me","what":"flip"},
        "flags":[{"name":"X_ENABLED","value":"true","gates":"gate x","confirm":false},
                 {"name":"AUTH_DISABLED","value":"false","gates":"auth","confirm":true},
                 {"name":"MODE","value":"fast","gates":"","confirm":false}]}]}"#;

    fn raw() -> Raw {
        serde_json::from_str(JSON).unwrap()
    }

    fn req(name: &str, value: &str, confirm: bool) -> Set {
        Set {
            app: "a".into(),
            name: name.into(),
            value: value.into(),
            confirm,
        }
    }

    #[test]
    fn a_listed_bool_flag_flips() {
        assert_eq!(
            set_argv(&raw(), &req("X_ENABLED", "false", false)).unwrap(),
            ["app-flags", "set", "a", "X_ENABLED", "false"]
        );
    }

    #[test]
    fn a_guarded_flag_needs_its_confirmation_and_passes_it_on() {
        let e = set_argv(&raw(), &req("AUTH_DISABLED", "true", false)).unwrap_err();
        assert!(e.contains("confirm"), "{e}");
        assert_eq!(
            set_argv(&raw(), &req("AUTH_DISABLED", "true", true)).unwrap(),
            [
                "app-flags",
                "set",
                "a",
                "AUTH_DISABLED",
                "true",
                "--confirm"
            ]
        );
    }

    #[test]
    fn what_master_does_not_list_or_is_not_a_switch_never_reaches_an_argv() {
        for (name, value, why) in [
            ("NOPE", "true", "no flag"),
            ("X_ENABLED", "yes", "true or false"),
            ("X_ENABLED", "true; rm -rf /", "true or false"),
            ("MODE", "true", "change it by a PR"),
        ] {
            let e = set_argv(&raw(), &req(name, value, true)).unwrap_err();
            assert!(e.contains(why), "{name}={value}: {e}");
        }
        let mut other = req("X_ENABLED", "true", false);
        other.app = "b".into();
        assert!(set_argv(&raw(), &other).unwrap_err().contains("no flags"));
    }

    #[test]
    fn the_page_words_rollout_commit_and_switches() {
        let p = page(Ok(raw()));
        let a = &p.apps[0];
        assert_eq!((a.rollout.as_str(), a.level), ("pending", "warn"));
        assert_eq!(a.commit_text, "abc123def, me, 2026-11-30");
        assert_eq!(
            a.items.iter().map(|i| i.on).collect::<Vec<_>>(),
            [Some(true), Some(false), None]
        );
        assert_eq!(p.links[0].url, "https://x.test");
    }

    #[test]
    fn an_unread_cli_is_an_error_page_not_an_empty_one() {
        let p = page(Err("no token".into()));
        assert_eq!(p.error.as_deref(), Some("no token"));
        assert!(p.apps.is_empty());
    }
}
