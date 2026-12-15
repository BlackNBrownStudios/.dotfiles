//! The Apps inner tab of the Settings tab: the feature flags of the apps we run (home-config
//! `apps/<app>/flags.properties` on Forgejo master) and the one way to flip one from a page. `app-flags
//! --json` is the read and `app-flags set` the only writer; this module words the read once for the
//! agent-web tab, and checks a request against it (the app and flag are listed, the value is
//! true or false, a guarded flag carries its confirmation) before any argv is built. A flag is a
//! commit, not a live row: its rollout says whether the cluster already holds master's values.
//!
//! The same read cut to one app is that app's flags on its Releases page ([`of_app`]), and its
//! size is the flag count on the project's Releases tab ([`counts`]). Releases names an app by its
//! project and the flags by their home-config app directory, so the join is the channels: a
//! channel whose pin is `apps/<dir>/...` in the flags' repo (`pinned.repo` and `pinned.path`)
//! makes `apps/<dir>/flags.properties` its app's. A flag directory no channel pins (mem0) shows only on Releases > Flags.

use std::borrow::Cow;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::reading::State;
use crate::releases::{App as RelApp, Releases};
use crate::session_actions::{argv as argv_of, Runner};
use agent_core::fmt::counted;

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
    #[serde(deserialize_with = "crate::display::read::name")]
    pub label: Shown,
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
    /// The flag's `NAME` in its flags file.
    #[serde(rename = "name")]
    pub flag: String,
    /// `true` or `false`.
    #[serde(rename = "value")]
    pub setting: String,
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
    let f = flag(r, &req.app, &req.flag)?;
    if !matches!(req.setting.as_str(), "true" | "false") {
        return Err(format!(
            "{} takes true or false, not '{}'",
            req.flag, req.setting
        ));
    }
    if !matches!(f.value.as_str(), "true" | "false") {
        return Err(format!(
            "{} is '{}', not true or false: change it by a PR",
            req.flag, f.value
        ));
    }
    if f.confirm && !req.confirm {
        return Err(format!(
            "{}/{} guards auth or compliance: confirm it",
            req.app, req.flag
        ));
    }
    let mut a = argv_of(&[CLI, "set", &req.app, &req.flag, &req.setting]);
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The flag's `NAME` in its flags file.
    #[serde(rename = "name")]
    pub flag: String,
    /// Its value as the file holds it.
    #[serde(rename = "value")]
    pub setting: String,
    /// The value as a switch, when it is true or false: None is shown read-only.
    pub on: Option<bool>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub gates: Shown,
    /// The flip asks to be confirmed (auth, compliance).
    pub confirm: bool,
}

/// One app's flags and where they stand.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub app: String,
    pub path: String,
    /// `applied`, `pending` or `unread`.
    pub rollout: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub rollout_text: Shown,
    /// `ok`, `warn` or `muted`, for the pill.
    pub level: Cow<'static, str>,
    /// The commit that last changed the file: `cbfce520c, kblack0610, 2026-11-30`, its sha, author
    /// and date.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub commit_text: Shown,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub commit_what: Shown,
    pub items: Vec<Item>,
}

/// What the Apps group draws; `error` says so when `app-flags` could not be read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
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
                error: Some(Shown::note(&error)),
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
                level: level.into(),
                commit_text: Shown::note(
                    &[c.sha.as_str(), c.by.as_str(), c.at.get(..10).unwrap_or("")]
                        .iter()
                        .filter(|s| !s.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                commit_what: Shown::note(&c.what),
                items: a
                    .flags
                    .iter()
                    .map(|f| Item {
                        flag: f.name.clone(),
                        setting: f.value.clone(),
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

/// The `apps/<dir>/` prefixes `a`'s channels are pinned under in the flags' repo. `repo` is the
/// flags' `owner/home-config`, whose last part is the registry's name for it (`pinned.repo`).
fn prefixes(repo: &str, a: &RelApp) -> BTreeSet<String> {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    a.channels
        .iter()
        .filter(|c| c.pinned.repo.as_deref() == Some(name))
        .filter_map(|c| {
            let rest = c.pinned.path.as_deref()?.strip_prefix("apps/")?;
            let (dir, _) = rest.split_once('/')?;
            Some(format!("apps/{dir}/"))
        })
        .collect()
}

impl Page {
    /// The flag files of the directories `a`'s channels pin, and the in-app flag screens named
    /// for it.
    fn mine<'a>(&'a self, a: &RelApp) -> (Vec<&'a App>, Vec<&'a Link>) {
        let pre = prefixes(&self.repo, a);
        let files = self
            .apps
            .iter()
            .filter(|f| pre.iter().any(|d| f.path.starts_with(d.as_str())));
        let links = self.links.iter().filter(|l| l.app == a.project);
        (files.collect(), links.collect())
    }

    /// The page cut to one Releases app.
    pub fn of(&self, a: &RelApp) -> Page {
        let (files, links) = self.mine(a);
        Page {
            error: self.error.clone(),
            repo: self.repo.clone(),
            git_ref: self.git_ref.clone(),
            apps: files.into_iter().cloned().collect(),
            links: links.into_iter().cloned().collect(),
        }
    }
}

/// `#releases/apps/<app>`'s Flags: the page cut to `app`, None when Releases has no such app, or
/// why Releases did not read.
pub fn of_app(p: &Page, rel: &Releases, app: &str) -> Result<Option<Page>, String> {
    match rel.apps.iter().find(|a| a.project == app) {
        Some(a) => Ok(Some(p.of(a))),
        None if rel.apps.is_empty() && !rel.errors.is_empty() => {
            Err(crate::display::Shown::joined(&rel.errors, "; "))
        }
        None => Ok(None),
    }
}

/// One app's flags on the project's Releases tab: a count that links to the app's page.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Count {
    pub app: String,
    pub flags: usize,
    /// `13 flags`, `11 flags, in-app flags`, `in-app flags` or `no flags`; `, shared` when another
    /// of the project's apps pins the same flag file, so a flip there changes both.
    pub text: Shown,
}

/// The counts of every app the project's Releases tab lists (`version_page::owned`), or why the
/// flags did not read.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub error: Option<Shown>,
    pub apps: Vec<Count>,
}

pub fn counts(p: &Page, rel: &Releases, project: &str) -> Counts {
    if let Some(e) = &p.error {
        return Counts {
            error: Some(e.clone()),
            ..Default::default()
        };
    }
    let owned = crate::version_page::owned(rel, project);
    let mine: Vec<_> = owned.iter().map(|a| p.mine(a)).collect();
    let apps = owned
        .iter()
        .zip(&mine)
        .map(|(a, (files, links))| {
            let flags = files.iter().map(|f| f.items.len()).sum();
            let shared = files.iter().any(|f| {
                mine.iter()
                    .filter(|(o, _)| o.iter().any(|g| g.path == f.path))
                    .count()
                    > 1
            });
            let text = match (flags, links.is_empty()) {
                (0, true) => "no flags".to_string(),
                (0, false) => "in-app flags".to_string(),
                (n, true) => counted(n, "flag"),
                (n, false) => format!("{}, in-app flags", counted(n, "flag")),
            };
            let text = if shared {
                format!("{text}, shared")
            } else {
                text
            };
            Count {
                app: a.project.clone(),
                flags,
                text: Shown::note(&text),
            }
        })
        .collect();
    Counts { error: None, apps }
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
            flag: name.into(),
            setting: value.into(),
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
        crate::assert_reads_back(&p);
        let a = &p.apps[0];
        assert_eq!((a.rollout.as_str(), &*a.level), ("pending", "warn"));
        assert_eq!(a.commit_text, "abc123def, me, 2026-11-30");
        assert_eq!(
            a.items.iter().map(|i| i.on).collect::<Vec<_>>(),
            [Some(true), Some(false), None]
        );
        assert_eq!(p.links[0].url, "https://x.test");
    }

    /// A Releases read whose `game` pins `apps/a` (twice) in the flags' repo `r`, `apps/b` in
    /// another repo and one channel no file pins, whose `pmp` pins `apps/a` in another repo, and
    /// whose `pmp-web` and `pmp-api` (repo `o/pmp`) both pin `apps/a` in the flags' repo.
    fn rel() -> Releases {
        let pinned = |pin: &(&str, &str)| crate::releases::Release {
            pinned: crate::releases::Side {
                repo: Some(pin.0.into()).filter(|r: &String| !r.is_empty()),
                path: Some(pin.1.into()).filter(|p: &String| !p.is_empty()),
                ..Default::default()
            },
            ..Default::default()
        };
        let app = |project: &str, pins: &[(&str, &str)]| RelApp {
            project: project.into(),
            channels: pins.iter().map(pinned).collect(),
            ..Default::default()
        };
        let a = ("r", "apps/a/kustomization.yaml");
        Releases {
            apps: vec![
                app(
                    "game",
                    &[a, a, ("platform", "apps/b/deploy.yaml"), ("", "")],
                ),
                app("pmp", &[("platform", "apps/a/deploy.yaml")]),
                RelApp {
                    repo: "o/pmp".into(),
                    ..app("pmp-api", &[a])
                },
                RelApp {
                    repo: "o/pmp".into(),
                    ..app("pmp-web", &[a])
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn an_app_gets_the_flag_files_its_channels_pin_in_the_flags_repo_and_its_links() {
        let p = page(Ok(raw()));
        let r = rel();
        let game = of_app(&p, &r, "game").unwrap().unwrap();
        assert_eq!(
            game.apps.iter().map(|a| a.app.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        assert_eq!(game.apps[0].items.len(), 3);
        assert!(game.links.is_empty());
        let pmp = of_app(&p, &r, "pmp").unwrap().unwrap();
        assert!(
            pmp.apps.is_empty(),
            "apps/a in another repo is not the flags' apps/a"
        );
        assert_eq!(pmp.links[0].url, "https://x.test");
        assert!(matches!(of_app(&p, &r, "nope"), Ok(None)));
        let unread = Releases {
            errors: vec![crate::display::Shown::note("release-state show: gone")],
            ..Default::default()
        };
        assert_eq!(
            of_app(&p, &unread, "game").unwrap_err(),
            "release-state show: gone"
        );
    }

    #[test]
    fn a_project_counts_each_app_s_flags() {
        let c = counts(&page(Ok(raw())), &rel(), "game");
        assert_eq!(c.error, None);
        assert_eq!(c.apps.len(), 1);
        assert_eq!((c.apps[0].flags, c.apps[0].text.full()), (3, "3 flags"));
        let pmp = counts(&page(Ok(raw())), &rel(), "pmp");
        let texts: Vec<_> = pmp
            .apps
            .iter()
            .map(|a| (a.app.as_str(), a.text.full()))
            .collect();
        assert_eq!(
            texts,
            [
                ("pmp", "in-app flags"),
                ("pmp-api", "3 flags, shared"),
                ("pmp-web", "3 flags, shared")
            ],
            "two apps pinning one flag file say so; game's file is its own"
        );
        let down = counts(&page(Err("no token".into())), &rel(), "game");
        assert_eq!(down.error.as_ref().map(Shown::full), Some("no token"));
        assert!(down.apps.is_empty());
    }

    #[test]
    fn an_unread_cli_is_an_error_page_not_an_empty_one() {
        let p = page(Err("no token".into()));
        crate::assert_reads_back(&p);
        assert_eq!(p.error.as_ref().map(Shown::full), Some("no token"));
        assert!(p.apps.is_empty());
    }
}
