//! Releases > Flags and an app page's Flags described once (`view`): where a flip commits, each
//! flag file's rollout and last commit, the in-app flag screens, then every flag in one table
//! whose value carries its switch (agent-web's `rel-flip` control). Only agent-web reads the
//! flags (Forgejo and the cluster, `app_flags::read`); the terminal says where they are
//! (`flags_elsewhere`).

use std::collections::HashMap;

use super::{cut, pre};
use crate::app_flags::{App, Page};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::release_lists::{self, Flag};
use crate::view::{Cell, Col, Ctl, Flip, Head, Part, Row, Run, Section, Table, Tone};

/// The flags of a read: every app's on Releases > Flags, or `app`'s own on its page (no app
/// column, and words for an app with no flag file beside its channels). `q` is the view the
/// table's `rf` keys ask for.
pub fn flags(p: &Page, q: &HashMap<String, String>, app: Option<&str>) -> Vec<Section> {
    if let Some(e) = &p.error {
        return vec![Section {
            id: "flags",
            head: Some(Head::new("Flags", Tone::Bad, None)),
            parts: vec![Part::Tiles {
                tiles: vec![crate::view::Tile::figure(
                    "Flags",
                    crate::reading::NOT_READ,
                    Tone::Bad,
                )
                .noted(e.full())],
            }],
        }];
    }
    if app.is_some() && p.apps.is_empty() && p.links.is_empty() {
        return vec![Section {
            id: "flags",
            head: Some(Head {
                count: Some("0".into()),
                ..Head::new("Flags", Tone::Plain, None)
            }),
            parts: vec![none_here(&p.repo)],
        }];
    }
    let mut parts = vec![Part::Line {
        runs: vec![
            Run::new("Flips commit to", Tone::Dim),
            Run::new(&p.repo, Tone::Plain),
            Run::new(&p.git_ref, Tone::Dim),
        ],
    }];
    parts.extend(p.apps.iter().map(file));
    parts.extend(p.links.iter().map(|l| Part::Line {
        runs: vec![
            Run::link(l.label.full(), l.url.clone()),
            Run::new(l.note.full(), Tone::Dim),
        ],
    }));
    let (table, count) = table(p, q, app.is_some());
    parts.push(table);
    vec![Section {
        id: "flags",
        head: Some(Head {
            count: Some(count),
            ..Head::new("Flags", Tone::Plain, None)
        }),
        parts,
    }]
}

/// An app page's words for an app with no flag file beside its channels: where every app's are.
fn none_here(repo: &str) -> Part {
    let none = format!("No flag file sits beside this app's channels in {repo}.");
    let all = Link::to(Kind::Section, "releases/flags").href();
    Part::Line {
        runs: vec![
            Run::new(&none, Tone::Dim),
            Run::link("Releases > Flags", all),
            Run::new("lists every app's.", Tone::Dim),
        ],
    }
}

/// Every flag in one table under the `rf` view keys, its app column left out on an app's page
/// (`one`), and the count the view shows.
fn table(p: &Page, q: &HashMap<String, String>, one: bool) -> (Part, String) {
    let rows = release_lists::flags(p);
    let (kept, view) = cut(&rows, q, "flags");
    let count = view.count();
    let mut cols = vec![
        Col::new("app", "app", false, 2).capped(16),
        Col::new("name", "flag", false, 0).capped(28),
        Col::new("value", "value", false, 0).capped(12),
        Col::new("gates", "gates", false, 1).flex(12),
    ];
    if one {
        cols.remove(0);
    }
    let t = Part::table(Table {
        pre: pre("flags"),
        id: "rel-rf",
        hint: "search, or app:site",
        head: None,
        view: Some(view),
        rows: kept.into_iter().map(|f| row(f, one)).collect(),
        cols,
        empty: Some(Shown::note_kept("No flag in these files.")),
        more: None,
    });
    (t, count)
}

/// One flag file: its app, whether the cluster holds what the branch says, the commit that last
/// changed it, and its path.
fn file(a: &App) -> Part {
    let rollout = match a.level.as_ref() {
        "ok" => Tone::Ok,
        "warn" => Tone::Warn,
        _ => Tone::Dim,
    };
    let runs = [
        Run::new(&a.app, Tone::Head),
        Run::new(a.rollout_text.full(), rollout),
        Run::new(a.commit_text.full(), Tone::Dim),
        Run::new(&a.path, Tone::Plain),
        Run::new(a.commit_what.full(), Tone::Dim),
    ];
    // A file read without its commit says nothing in its place, not an empty run.
    Part::Line {
        runs: runs
            .into_iter()
            .filter(|r| !r.text.full().is_empty())
            .collect(),
    }
}

/// One flag: its value with its switch (`app/NAME`, the value a click commits), or, for a value
/// that is not a yes or no, the words that it changes by a PR. `one` leaves the app out.
fn row(f: &Flag, one: bool) -> Row {
    let value = match f.item.on {
        Some(on) => Cell {
            ctl: Some(Ctl {
                flip: Some(Flip {
                    to: !on,
                    confirm: f.item.confirm,
                }),
                ..Ctl::new("rel-flip", &format!("{}/{}", f.app, f.item.flag))
            }),
            ..Cell::tone(&f.item.setting, Tone::Head)
        },
        None => Cell {
            more: vec![Run::new("change it by a PR", Tone::Dim)],
            ..Cell::tone(&f.item.setting, Tone::Head)
        },
    };
    let mut cells = vec![
        Cell::new(f.app),
        Cell::new(&f.item.flag),
        value,
        Cell::new(f.item.gates.full()),
    ];
    if one {
        cells.remove(0);
    }
    Row::of(cells)
}

/// Where the flags are, for the terminal, which reads neither Forgejo nor the cluster: on the
/// Flags tab, agent-web's Releases; on an app's pane, that app's agent-web page.
pub fn flags_elsewhere(app: Option<&str>) -> Section {
    let part = match app {
        None => Part::line("Flags (each app's Forgejo repo and cluster deploy) are drawn in agent-web's Releases only.", Tone::Plain),
        Some(app) => {
            let to = Link::to(Kind::App, app.to_string()).href();
            Part::Field {
                label: "Flags",
                runs: vec![Run::new(
                    &format!("in agent-web only: Releases > Apps > {app} ({to})"),
                    Tone::Dim,
                )],
            }
        }
    };
    Section {
        id: "flags",
        head: None,
        parts: vec![part],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_flags::Item;

    fn item(flag: &str, setting: &str, on: Option<bool>, confirm: bool) -> Item {
        Item {
            flag: flag.into(),
            setting: setting.into(),
            on,
            confirm,
            ..Item::default()
        }
    }

    fn sample() -> Page {
        Page {
            repo: "o/home-config".into(),
            git_ref: "master".into(),
            apps: vec![App {
                app: "site".into(),
                path: "apps/site/flags.env".into(),
                level: "warn".into(),
                items: vec![
                    item("SIGNUP", "true", Some(true), true),
                    item("THEME", "dark", None, false),
                ],
                ..App::default()
            }],
            ..Page::default()
        }
    }

    fn table(s: &Section) -> &Table {
        s.parts
            .iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .expect("a flags table")
    }

    #[test]
    fn a_yes_or_no_flag_carries_its_switch_and_any_other_value_changes_by_a_pr() {
        let s = &flags(&sample(), &HashMap::new(), None)[0];
        assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("2"));
        let t = table(s);
        let keys: Vec<&str> = t.cols.iter().map(|c| c.key).collect();
        assert_eq!(keys, ["app", "name", "value", "gates"]);
        let ctl = t.rows[0].cells[2].ctl.as_ref().expect("a switch");
        assert_eq!((ctl.ctl, ctl.target.as_str()), ("rel-flip", "site/SIGNUP"));
        assert_eq!(
            ctl.flip,
            Some(Flip {
                to: false,
                confirm: true
            })
        );
        let pr = &t.rows[1].cells[2];
        assert!(pr.ctl.is_none());
        assert_eq!(pr.more[0].text.full(), "change it by a PR");
    }

    #[test]
    fn an_apps_page_leaves_its_app_out_and_says_where_every_apps_flags_are_when_it_has_none() {
        let s = &flags(&sample(), &HashMap::new(), Some("site"))[0];
        let t = table(s);
        assert_eq!(t.cols[0].key, "name");
        assert_eq!(t.rows[0].cells.len(), t.cols.len());
        let bare = Page {
            repo: "o/home-config".into(),
            ..Page::default()
        };
        let s = &flags(&bare, &HashMap::new(), Some("site"))[0];
        let Part::Line { runs } = &s.parts[0] else {
            panic!("a line");
        };
        assert!(runs[0].text.full().ends_with("in o/home-config."));
        assert_eq!(runs[1].href.as_deref(), Some("#releases/flags"));
        let failed = Page {
            error: Some(Shown::note("app-flags: no token")),
            ..sample()
        };
        let s = &flags(&failed, &HashMap::new(), None)[0];
        assert_eq!(
            s.head.as_ref().unwrap().tone,
            Tone::Bad,
            "a failed read is a failure"
        );
        assert!(!s.parts.iter().any(|p| matches!(p, Part::Table(_))));
    }
}
