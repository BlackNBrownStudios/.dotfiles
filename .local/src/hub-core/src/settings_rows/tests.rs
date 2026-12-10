use super::*;
use crate::display::Shown;
use crate::settings_live::Quarantine;
use crate::table::View;

fn hold(resource: &str, kind: &str, by: &str, level: &'static str) -> HoldRow {
    HoldRow {
        resource: resource.into(),
        kind: kind.into(),
        by: by.into(),
        since: "12-07 09:00".into(),
        until: "-".into(),
        reason: Shown::note(&format!("{resource} held for the release")),
        can_release: kind != "claim",
        level,
        ..HoldRow::default()
    }
}

fn holds() -> Vec<HoldRow> {
    vec![
        hold("dispatch", "load", "human", "ok"),
        hold("gpu", "resource", "agent-3", "warn"),
        hold("arc-pod-docker", "claim", "ucp-3442", "ok"),
    ]
}

fn names<R: Row>(v: &View, rows: &[R], name: impl Fn(&R) -> String) -> Vec<String> {
    v.summary(rows).0.into_iter().map(name).collect()
}

#[test]
fn a_hold_chip_keeps_its_kind_and_standing_keeps_the_old_ones() {
    let res = |h: &HoldRow| h.resource.clone();
    let v = View::new::<HoldRow>("", "claim", "", "");
    assert_eq!(names(&v, &holds(), res), ["arc-pod-docker"]);
    let v = View::new::<HoldRow>("", "standing", "", "");
    assert_eq!(names(&v, &holds(), res), ["gpu"]);
    let (_, t) = View::new::<HoldRow>("", "", "", "").summary(&holds());
    assert_eq!(t.total, 3);
    assert!(
        t.states.iter().all(|c| c.n > 0),
        "an empty kind's chip is hidden"
    );
}

#[test]
fn a_by_term_and_a_bare_word_find_holds() {
    let res = |h: &HoldRow| h.resource.clone();
    let v = View::new::<HoldRow>("by:human", "", "", "");
    assert_eq!(names(&v, &holds(), res), ["dispatch"]);
    let v = View::new::<HoldRow>("gpu", "", "", "");
    assert_eq!(
        names(&v, &holds(), res),
        ["gpu"],
        "a word finds a hold by its reason"
    );
}

fn watch(name: &str, state: &str, system: &str, paused: bool, quarantined: bool) -> WatchRow {
    WatchRow {
        name: name.into(),
        state: state.into(),
        severity: if state == "TRIP" { "high" } else { "low" }.into(),
        system: system.into(),
        what: Shown::note(&format!("{name} checks the {system} queue")),
        paused,
        quarantine: quarantined.then(|| Quarantine {
            until: "12-08 10:00".into(),
            owner: "human".into(),
            why: Shown::note("waits on the runner fix"),
        }),
        ..WatchRow::default()
    }
}

fn watches() -> Vec<WatchRow> {
    vec![
        watch("ci-red", "TRIP", "ci", false, true),
        watch("disk-full", "ERROR", "infra", false, false),
        watch("queue-age", "OK", "fleet", false, false),
        watch("old-probe", "TRIP", "ci", true, false),
    ]
}

#[test]
fn red_is_a_live_watch_that_trips_and_paused_and_quarantined_keep_theirs() {
    let name = |w: &WatchRow| w.name.clone();
    let v = View::new::<WatchRow>("", "red", "", "");
    assert_eq!(
        names(&v, &watches(), name),
        ["ci-red", "disk-full"],
        "a paused watch is not red"
    );
    let v = View::new::<WatchRow>("", "paused", "", "");
    assert_eq!(names(&v, &watches(), name), ["old-probe"]);
    let v = View::new::<WatchRow>("", "quarantined", "", "");
    assert_eq!(names(&v, &watches(), name), ["ci-red"]);
}

#[test]
fn a_system_term_and_a_bare_word_find_watches() {
    let name = |w: &WatchRow| w.name.clone();
    let v = View::new::<WatchRow>("system:ci", "", "", "");
    assert_eq!(names(&v, &watches(), name), ["ci-red", "old-probe"]);
    let v = View::new::<WatchRow>("runner fix", "", "", "");
    assert_eq!(
        names(&v, &watches(), name),
        ["ci-red"],
        "a word finds a quarantine's why"
    );
}

fn project(
    name: &str,
    intake: &'static str,
    inbox: &'static str,
    dispatch: &'static str,
    share: Option<u32>,
) -> ProjectRow {
    ProjectRow {
        profile: "personal".into(),
        name: name.into(),
        stage: "beta".into(),
        intake: intake.into(),
        inbox: inbox.into(),
        dispatch: dispatch.into(),
        share,
        prio: if name == "game" {
            "focus".into()
        } else {
            "normal".into()
        },
        ..ProjectRow::default()
    }
}

fn projects() -> Vec<ProjectRow> {
    vec![
        project("dotfiles", "open", "on", "on", None),
        project("game", "paused", "on", "on", Some(40)),
        project("notes", "open", "off", "off", None),
        project("unity", "open", "on", "backfill", None),
    ]
}

#[test]
fn the_intake_chips_keep_a_paused_board_and_an_inbox_off() {
    let rows: Vec<IntakeSwitches> = projects().into_iter().map(IntakeSwitches).collect();
    let name = |r: &IntakeSwitches| r.0.name.clone();
    let v = View::new::<IntakeSwitches>("", "paused", "", "");
    assert_eq!(names(&v, &rows, name), ["game"]);
    let v = View::new::<IntakeSwitches>("", "inbox off", "", "");
    assert_eq!(names(&v, &rows, name), ["notes"]);
    let v = View::new::<IntakeSwitches>("inbox:on", "", "", "");
    assert_eq!(names(&v, &rows, name), ["dotfiles", "game", "unity"]);
    let v = View::new::<IntakeSwitches>("note", "", "", "");
    assert_eq!(
        names(&v, &rows, name),
        ["notes"],
        "a word finds a board by its name"
    );
}

#[test]
fn the_dispatch_chips_keep_an_off_a_capped_and_a_focused_project() {
    let rows: Vec<DispatchSwitches> = projects().into_iter().map(DispatchSwitches).collect();
    let name = |r: &DispatchSwitches| r.0.name.clone();
    let v = View::new::<DispatchSwitches>("", "off", "", "");
    assert_eq!(names(&v, &rows, name), ["notes"]);
    let v = View::new::<DispatchSwitches>("", "backfill", "", "");
    assert_eq!(names(&v, &rows, name), ["unity"]);
    let mut with_core = rows.clone();
    with_core.push(DispatchSwitches(project(
        "dodgin", "open", "on", "core", None,
    )));
    let v = View::new::<DispatchSwitches>("", "core", "", "");
    assert_eq!(names(&v, &with_core, name), ["dodgin"]);
    let v = View::new::<DispatchSwitches>("", "capped", "", "");
    assert_eq!(names(&v, &rows, name), ["game"]);
    let v = View::new::<DispatchSwitches>("focus:focus", "", "", "");
    assert_eq!(names(&v, &rows, name), ["game"]);
    let v = View::new::<DispatchSwitches>("", "", "share", "");
    assert_eq!(
        names(&v, &rows, name)[0],
        "game",
        "share sorts and a project with none goes last"
    );
}

#[test]
fn a_switch_row_serializes_as_the_project_row_it_wraps() {
    let p = projects().remove(1);
    assert_eq!(
        serde_json::to_value(IntakeSwitches(p.clone())).unwrap(),
        serde_json::to_value(&p).unwrap()
    );
}

#[test]
fn since_and_until_sort_by_the_time_they_name_not_the_weekday() {
    let at = |resource: &str, since: &str, since_at: Option<i64>| HoldRow {
        since: since.into(),
        since_at,
        ..hold(resource, "load", "human", "ok")
    };
    let rows = [
        at("mon", "Mon 07 Dec 08:00", Some(1_765_094_400)),
        at("fri", "Fri 04 Dec 09:00", Some(1_764_838_800)),
        at("none", "-", None),
    ];
    let res = |h: &HoldRow| h.resource.clone();
    let v = View::new::<HoldRow>("", "", "since", "asc");
    assert_eq!(names(&v, &rows, res), ["fri", "mon", "none"]);
    let v = View::new::<HoldRow>("", "", "since", "desc");
    assert_eq!(names(&v, &rows, res), ["mon", "fri", "none"]);
}

fn event(when: i64, at: &str, key: &str, op: &str, by: &str) -> Event {
    Event {
        when,
        at: at.into(),
        key: key.into(),
        op: op.into(),
        by: by.into(),
        what: Shown::note(&format!("{op} {key}")),
    }
}

fn events() -> Vec<Event> {
    vec![
        event(300, "Fri 09:00", "pace.A", "set", "human"),
        event(100, "Tue 10:00", "pace.B", "end", "agent-web"),
        event(200, "Wed 11:00", "pace.A", "refused", "CLAUDECODE=1"),
    ]
}

#[test]
fn a_recent_change_chip_is_its_op_and_a_setting_term_finds_its_key() {
    let key = |e: &Event| e.key.clone();
    let v = View::new::<Event>("", "refused", "", "");
    assert_eq!(names(&v, &events(), key), ["pace.A"]);
    let v = View::new::<Event>("setting:pace.A", "", "", "");
    assert_eq!(names(&v, &events(), key).len(), 2);
    let (_, t) = View::new::<Event>("", "", "", "").summary(&events());
    assert_eq!(t.total, 3);
    assert!(
        t.states.iter().all(|c| c.n > 0),
        "an op with no row is hidden"
    );
}

#[test]
fn recent_changes_sort_by_the_second_not_the_weekday_they_show() {
    let at = |e: &Event| e.at.clone();
    let v = View::new::<Event>("", "", "when", "asc");
    assert_eq!(
        names(&v, &events(), at),
        ["Tue 10:00", "Wed 11:00", "Fri 09:00"]
    );
}
