//! The Flow tab's action menus (`actmenu`), one per record the page lists, each from what
//! agent-web draws on that record: an item's from flow.json's `actions` for its state (the rail
//! state's `actions`, `queue.js` `qBars`), a candidate's the backlog's Start, Sooner, Later,
//! Priority and Drop (`candidates.js`), an inbox line's the triage buttons (`triage.js`) with the
//! inbox's Propose, Apply and `#inbox/off` switches, and a rail stage's its hold switch
//! (`flow.js`).

use std::collections::BTreeSet;

use hub_core::action_table::{self, Args, Confirm, Record};
use hub_core::flow::{Link, Rail, Toggle};
use hub_core::intake_review::{Line, Review};
use hub_core::queue::{Candidate, Item, State};
use hub_core::session_actions::Snapshot;
use hub_core::tasks::{Verb, Write};

use crate::actmenu::{Entry, Field, Menu, Run};

/// How long a repo hold from an item, and a stage hold from the rail, last: the web's 4 hours.
pub const HOLD_HOURS: &str = "4";
/// The reason a rail hold is written with, as agent-web's rail writes it.
pub const RAIL_REASON: &str = "held from Flow";

fn args(kv: &[(&str, &str)]) -> Args {
    kv.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A table row by name; None when the table has no such row (flow.json names one it lost).
fn row(name: &str, kv: &[(&str, &str)]) -> Option<Entry> {
    action_table::find(name).map(|d| Entry::row(&d, args(kv)))
}

/// The rows flow.json lists for a row in `i`'s state: the rail's `actions` for that state id.
pub fn actions_of(rail: &Rail, i: &Item) -> Vec<String> {
    let key = serde_json::to_value(i.state)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    rail.actions.get(&key).cloned().unwrap_or_default()
}

/// The live session a session row on item `slug` acts on: the one unparked pane whose queue
/// items hold the slug, read when the row runs, as the Sessions tab's actions re-read theirs.
pub fn session_of(s: &Snapshot, slug: &str) -> Result<String, String> {
    s.agents
        .iter()
        .map(|(_, s)| s)
        .find(|s| !s.parked && s.item_ids.iter().any(|i| i == slug))
        .map(|s| s.target.clone())
        .ok_or_else(|| format!("no live session holds {slug}"))
}

/// An item's menu: each row flow.json lists for its state, on the record it acts on. An item row
/// acts on the slug, a repo hold on the repo its PR is in for `HOLD_HOURS`, a session row on the
/// live session holding the slug (found when it runs). A done item reopens only from a failed
/// close, as on the web.
pub fn item(i: &Item, actions: &[String]) -> Menu {
    let mut out = vec![];
    for name in actions {
        if name == "item-reopen" && i.status.as_deref() != Some("failed") {
            continue;
        }
        let Some(def) = action_table::find(name) else {
            continue;
        };
        let e = match def.on {
            Record::Item if name == "item-cancel" && i.state == State::Running => {
                Entry::row(&def, args(&[("target", &i.slug)])).named("Stop and cancel")
            }
            Record::Item | Record::Session => Entry::row(&def, args(&[("target", &i.slug)])),
            Record::Hold => match i.repo() {
                Some(repo) => {
                    let mut e = Entry::row(&def, args(&[("target", repo), ("hours", HOLD_HOURS)]))
                        .named(format!("Hold {repo} {HOLD_HOURS}h"));
                    e.describe = format!(
                        "hold {repo} for {HOLD_HOURS} hours: dispatch skips its rows and agent-land merges no PR into it"
                    );
                    e
                }
                None => Entry::row(&def, args(&[("target", ""), ("hours", HOLD_HOURS)]))
                    .off("its PR names no repo"),
            },
            _ => continue,
        };
        out.push(e);
    }
    Menu::new(format!("item {}", i.slug), out)
}

/// `c` on an item: its menu at Cancel's confirm. A state whose flow.json row lists no cancel
/// still gets the table's, so `c` cancels any item it is pressed on (the tab refuses a done one).
pub fn cancel(i: &Item, actions: &[String]) -> Result<Menu, String> {
    let mut m = item(i, actions);
    let has = m.entries.iter().any(|e| {
        matches!(
            &e.run,
            Run::Table {
                name: "item-cancel",
                ..
            }
        )
    });
    if !has {
        m.entries.extend(row("item-cancel", &[("target", &i.slug)]));
    }
    m.armed("item-cancel")
        .ok_or_else(|| "no cancel row in the action table".into())
}

fn board(c: &Candidate, verb: Verb) -> Run {
    Run::Board(Write {
        profile: c.profile.clone(),
        project: c.project.clone(),
        owner: c.owner.clone(),
        verb,
    })
}

fn plain(label: &str, describe: &str, run: Run) -> Entry {
    Entry {
        label: label.into(),
        describe: describe.into(),
        confirm: Confirm::No,
        danger: false,
        fields: vec![],
        run,
        off: None,
    }
}

/// A backlog candidate's menu: the board row's Start (`fleet-dispatch promote`), one release
/// Sooner or Later, its Priority and Drop, the writes agent-web's backlog row makes.
pub fn candidate(c: &Candidate) -> Menu {
    let raw = || c.raw_line.clone();
    let mut start = plain(
        "Start",
        "queue the row now: fleet-dispatch promotes it and adds its item",
        Run::Board(c.start()),
    );
    if c.held {
        start = start.off(format!("an active item holds its area {}", c.area));
    }
    let mut prio = plain(
        "Priority",
        "set the row's priority tag",
        board(
            c,
            Verb::Tag {
                raw: raw(),
                add: vec![],
                remove: vec![],
            },
        ),
    );
    prio.fields = vec![Field::new("level", "urgent, high, normal or low", true)];
    let mut drop = plain(
        "Drop",
        "close the row undelivered, kept with the why",
        board(
            c,
            Verb::Drop {
                raw: raw(),
                why: None,
                dup: None,
            },
        ),
    );
    (drop.confirm, drop.danger) = (Confirm::Once, true);
    drop.fields = vec![Field::new("why", "why", true)];
    Menu::new(
        format!("candidate {} {}", c.project, c.key),
        vec![
            start,
            plain(
                "Sooner",
                "move the row one release sooner",
                board(c, Verb::Promote { raw: raw() }),
            ),
            plain(
                "Later",
                "move the row one release later",
                board(c, Verb::Demote { raw: raw() }),
            ),
            prio,
            drop,
        ],
    )
}

/// An outbox line has no project and no owner.
fn outbox(l: &Line) -> bool {
    l.owner.is_none()
}

/// Why a kept answer cannot be changed on `l`: no sweep reads it, or no dry run kept one yet.
pub fn unkept(l: &Line) -> Option<String> {
    if l.off {
        return Some(format!(
            "{}: no sweep reads it",
            l.held.as_ref().map_or("inbox off", |h| h.full())
        ));
    }
    l.hash
        .is_none()
        .then(|| "no kept answer yet: Propose keeps one".into())
}

/// An inbox line's triage, then the inbox's own Propose, Apply and switches. The line's File
/// as, Dup of, Skip and To sheet change its kept answer (`intake-change`), Move routes an outbox
/// line (`outbox-move`) and Drop takes any line out filing nothing (`outbox-drop`, `inbox-drop`).
pub fn inbox(r: &Review, l: Option<&Line>, approved: &BTreeSet<String>) -> Menu {
    let mut out = vec![];
    if let Some(l) = l {
        out.extend(line(r, l));
    }
    out.extend(row("intake-propose", &[]).map(|mut e| {
        e.fields.clear();
        e
    }));
    let only: Vec<&str> = approved.iter().map(String::as_str).collect();
    if let Some(mut e) = row("intake-apply", &[("only", &only.join(","))]) {
        e.label = format!("Apply {} approved", only.len());
        if only.is_empty() {
            e = e.off("m marks a kept answer to approve");
        }
        out.push(e);
    }
    for b in &r.inboxes {
        let (to, does) = if b.off {
            ("on", "the next triage pass reads its lines")
        } else {
            ("off", "no sweep reads its lines until it is on")
        };
        if let Some(mut e) = row(
            "project-switch",
            &[
                ("profile", &b.profile),
                ("target", &b.project),
                ("field", "inbox"),
                ("value", to),
            ],
        ) {
            e.label = format!("{} inbox {to}", b.project);
            e.describe = format!("switch {}'s inbox {to}: {does}", b.project);
            out.push(e);
        }
    }
    let title = l.map_or("inbox".into(), |l| format!("inbox {}: {}", l.from, l.text));
    Menu::new(title, out)
}

fn line(r: &Review, l: &Line) -> Vec<Entry> {
    let hash = l.hash.as_deref().unwrap_or_default();
    let change = |label: &str, kv: &[(&str, &str)], fields: Vec<Field>| {
        let mut a = vec![("target", hash)];
        a.extend_from_slice(kv);
        row("intake-change", &a).map(|mut e| {
            e.label = label.into();
            e.fields = fields;
            match unkept(l) {
                Some(why) => e.off(why),
                None => e,
            }
        })
    };
    let rows = Field {
        value: l.written().to_string(),
        ..Field::new("rows", "rows to file", true)
    };
    let mut out: Vec<Entry> = [
        change("File as", &[("action", "file")], vec![rows]),
        change(
            "Dup of",
            &[("action", "dup")],
            vec![Field::new("id", "the row it duplicates", true)],
        ),
        change(
            "Skip",
            &[("action", "skip")],
            vec![Field::new("why", "why", true)],
        ),
        change("To sheet", &[("action", "file"), ("lane", "human")], vec![]),
    ]
    .into_iter()
    .flatten()
    .collect();
    if outbox(l) {
        out.extend(row("outbox-move", &[("target", &l.raw_line)]).map(|mut e| {
            e.fields = vec![Field::new(
                "project",
                format!("project ({})", r.projects.join(" ")),
                true,
            )];
            if l.off {
                e = e.off(l.held.as_ref().map_or("inbox off", |h| h.full()));
            }
            e
        }));
        out.extend(row("outbox-drop", &[("target", &l.raw_line)]));
    } else {
        let owner = l.owner.as_deref().unwrap_or_default();
        let at = [
            ("target", l.raw_line.as_str()),
            ("project", &l.from),
            ("owner", owner),
        ];
        out.extend(row("inbox-drop", &at));
    }
    out
}

/// A rail stage's switch, as agent-web's rail flips it: a running or gate-paused one holds for
/// `HOLD_HOURS` or until released, a held one the human may lift releases. A claim's lock has no
/// switch, and says why.
pub fn link(l: &Link) -> Result<Menu, String> {
    let name = l.label.full();
    let ask = |mut e: Entry, label: String| {
        e.label = label;
        e.confirm = Confirm::Once;
        e.describe = format!(
            "hold {name}: nothing moves {} until it ends or is released",
            l.path
        );
        e
    };
    let entries = match l.switch {
        Toggle::Hold => [
            row(
                "hold-set",
                &[
                    ("target", &l.resource),
                    ("hours", HOLD_HOURS),
                    ("reason", RAIL_REASON),
                ],
            )
            .map(|e| ask(e, format!("Hold {HOLD_HOURS} hours"))),
            row(
                "hold-set",
                &[
                    ("target", &l.resource),
                    ("hours", hub_core::settings_live::UNTIL_RELEASED),
                    ("reason", RAIL_REASON),
                ],
            )
            .map(|e| ask(e, "Hold until released".into())),
        ]
        .into_iter()
        .flatten()
        .collect(),
        Toggle::Release => row("hold-release", &[("target", &l.resource)])
            .into_iter()
            .collect(),
        Toggle::Locked => {
            return Err(format!(
                "{name}: a session's claim holds it, and its holder releases it"
            ))
        }
        Toggle::HumanInLoop => {
            return Err(format!(
                "{name}: human in loop, which the human sets off in Settings (human.in_loop)"
            ))
        }
        Toggle::None => {
            let why = l
                .stop
                .as_ref()
                .map_or("its holds could not be read", |s| s.full());
            return Err(format!("{name}: no switch, {why}"));
        }
    };
    Ok(Menu::new(format!("stage {name}"), entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item_in(state: State, status: Option<&str>, pr: Option<&str>) -> Item {
        Item {
            slug: "ar-1".into(),
            state,
            status: status.map(Into::into),
            pr: pr.map(Into::into),
            ..Item::default()
        }
    }

    fn names(m: &Menu) -> Vec<String> {
        m.entries.iter().map(|e| e.label.clone()).collect()
    }

    fn acts(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_items_menu_is_its_states_flow_json_rows_on_their_records() {
        let i = item_in(State::Review, None, Some("Kblack0610-lab/.dotfiles#12"));
        let m = item(&i, &acts(&["item-requeue", "hold-repo"]));
        assert_eq!(names(&m), ["Back to queue", "Hold .dotfiles 4h"]);
        let Run::Table { args, .. } = &m.entries[1].run else {
            panic!("a table row");
        };
        assert_eq!(
            (args["target"].as_str(), args["hours"].as_str()),
            (".dotfiles", "4")
        );
        assert!(
            m.entries[1].fields.iter().all(|f| !f.required),
            "only the optional reason is typed"
        );
        let bare = item(
            &item_in(State::Review, None, Some("12")),
            &acts(&["hold-repo"]),
        );
        assert_eq!(bare.entries[0].off.as_deref(), Some("its PR names no repo"));
    }

    #[test]
    fn running_cancel_reads_stop_and_cancel_and_reopen_shows_only_for_a_failed_close() {
        let run = item(
            &item_in(State::Running, None, None),
            &acts(&["interrupt", "item-cancel"]),
        );
        assert_eq!(names(&run)[1], "Stop and cancel");
        let ok = item(
            &item_in(State::Done, Some("ok"), None),
            &acts(&["item-reopen"]),
        );
        assert!(ok.entries.is_empty());
        let failed = item(
            &item_in(State::Done, Some("failed"), None),
            &acts(&["item-reopen"]),
        );
        assert_eq!(names(&failed), ["Reopen"]);
        assert_eq!(
            failed.entries[0]
                .fields
                .iter()
                .map(|f| f.name)
                .collect::<Vec<_>>(),
            ["why"]
        );
    }

    #[test]
    fn c_arms_cancel_even_where_flow_json_lists_none() {
        let m = cancel(&item_in(State::Queued, None, None), &[]).expect("a queued item cancels");
        assert_eq!(names(&m), ["Cancel"]);
        let m = cancel(
            &item_in(State::Review, None, None),
            &acts(&["item-requeue"]),
        )
        .unwrap();
        assert_eq!(
            names(&m),
            ["Back to queue", "Cancel"],
            "the rest of the menu stays under Esc"
        );
    }

    #[test]
    fn a_held_candidate_cannot_start_and_drop_asks_why() {
        let c = Candidate {
            project: "lab".into(),
            key: "lab-3".into(),
            raw_line: "- [ ] x".into(),
            held: true,
            area: "web".into(),
            ..Candidate::default()
        };
        let m = candidate(&c);
        assert_eq!(names(&m), ["Start", "Sooner", "Later", "Priority", "Drop"]);
        assert!(m.entries[0].off.is_some());
        assert_eq!(m.entries[4].confirm, Confirm::Once);
        assert_eq!(m.entries[4].fields[0].name, "why");
    }

    fn waiting(from: &str, owner: Option<&str>, hash: Option<&str>, off: bool) -> Line {
        Line {
            profile: "home".into(),
            from: from.into(),
            owner: owner.map(Into::into),
            raw_line: "- a want".into(),
            text: hub_core::display::Shown::note("a want"),
            source: "human".into(),
            since: None,
            held: None,
            hash: hash.map(Into::into),
            says: None,
            off,
        }
    }

    fn inbox_review() -> Review {
        Review {
            projects: vec!["lab".into()],
            inboxes: vec![hub_core::intake_review::Inbox {
                profile: "home".into(),
                project: "lab".into(),
                lines: 1,
                off: true,
            }],
            ..Review::default()
        }
    }

    #[test]
    fn inbox_switch_uses_the_registered_confirmation() {
        let m = inbox(&inbox_review(), None, &BTreeSet::new());
        let e = m.entries.last().unwrap();
        assert_eq!(e.confirm, Confirm::Once);
        assert!(matches!(
            &e.run,
            Run::Table { name: "project-switch", args } if args["value"] == "on"
        ));
    }

    #[test]
    fn an_inbox_lines_menu_is_the_web_triage_and_the_inbox_switches() {
        let r = inbox_review();
        let l = waiting("outbox", None, Some("abc"), false);
        let m = inbox(&r, Some(&l), &BTreeSet::new());
        assert_eq!(
            names(&m),
            [
                "File as",
                "Dup of",
                "Skip",
                "To sheet",
                "Move",
                "Drop",
                "Propose",
                "Apply 0 approved",
                "lab inbox on"
            ]
        );
        assert_eq!(
            m.entries[0].fields[0].value, "a want",
            "File as starts from the line"
        );
        assert!(
            m.entries[7].off.is_some(),
            "nothing approved, nothing to apply"
        );
        let unread = waiting("lab", Some("human"), None, false);
        let m = inbox(&r, Some(&unread), &BTreeSet::from(["abc".to_string()]));
        assert_eq!(
            m.entries[0].off.as_deref(),
            Some("no kept answer yet: Propose keeps one")
        );
        let drop = m
            .entries
            .iter()
            .find(|e| e.label == "Drop")
            .expect("a project line drops");
        let Run::Table { name, args } = &drop.run else {
            panic!("a table row");
        };
        assert_eq!(
            (*name, args["project"].as_str(), args["owner"].as_str()),
            ("inbox-drop", "lab", "human")
        );
        assert!(m
            .entries
            .iter()
            .any(|e| e.label == "Apply 1 approved" && e.off.is_none()));
    }

    #[test]
    fn a_running_stage_holds_a_held_one_releases_and_a_locked_one_says_why() {
        let mut l = Link {
            key: "dispatch".into(),
            label: hub_core::display::Shown::name("dispatch"),
            from: "queued".into(),
            to: "running".into(),
            path: "queued -> running".into(),
            owner: "fleet-dispatch".into(),
            passes: None,
            count: None,
            state: hub_core::flow::LinkState::On,
            resource: "dispatch".into(),
            switch: Toggle::Hold,
            stop: None,
            held: None,
            hot: false,
            question: None,
            facts: vec![],
            problems_n: 0,
            problems: vec![],
            said: vec![],
        };
        let m = link(&l).expect("a running stage holds");
        assert_eq!(names(&m), ["Hold 4 hours", "Hold until released"]);
        let Run::Table { args, .. } = &m.entries[1].run else {
            panic!("a table row");
        };
        assert_eq!(args["hours"], hub_core::settings_live::UNTIL_RELEASED);
        l.switch = Toggle::Release;
        assert_eq!(names(&link(&l).unwrap()), ["Release"]);
        l.switch = Toggle::Locked;
        assert!(link(&l).is_err());
        l.switch = Toggle::HumanInLoop;
        assert!(link(&l).unwrap_err().contains("human.in_loop"));
    }
}
