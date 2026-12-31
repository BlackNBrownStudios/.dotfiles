use super::*;
use crate::settings_live::{Holds, Mode};
use serde_json::{json, Value};

fn item(key: &str, kind: &str, note: &str, level: &'static str) -> SettingRow {
    SettingRow {
        item: Item {
            key: key.into(),
            label: Shown::name(key),
            kind: kind.into(),
            value_str: "4".into(),
            source: "default".into(),
            source_text: Shown::sub("default"),
            note: Shown::note(note),
            level: level.into(),
            ..Item::default()
        },
        section: Shown::name("Capacity"),
    }
}

fn json_of(s: &Section) -> Value {
    serde_json::to_value(s).unwrap()
}

#[test]
fn a_key_carries_its_editor_and_a_locked_one_none() {
    let rows = [
        item("pace.MAX", "int", "", "ok"),
        item("safety.LOCK", "locked", "", "ok"),
    ];
    let kept: Vec<&SettingRow> = rows.iter().collect();
    let page = Page {
        tally: Tally {
            total: 2,
            stale: 1,
            stale_days: Some(30),
            ..Tally::default()
        },
        ..Page::default()
    };
    let v = json_of(&fleet(&page, &kept, None));
    let parts = v["parts"].as_array().unwrap();
    let tiles = parts[0]["tiles"].as_array().unwrap();
    let said: Vec<_> = tiles
        .iter()
        .map(|t| format!("{} {}", t["label"]["text"], t["value"]["text"]))
        .collect();
    assert_eq!(
        said,
        [
            "\"Settings\" \"2\"",
            "\"Off default\" \"0\"",
            "\"Windows\" \"0\"",
            "\"Stale\" \"1\""
        ]
    );
    assert_eq!(tiles[3]["tone"], "warn", "{v}");
    let table = &parts[1];
    // a fixed list (no view) has no prefix, search or head
    assert_eq!(table["pre"], "");
    assert!(table.get("head").is_none());
    let value = |r: usize| table["rows"][r]["cells"][2].clone();
    assert_eq!(
        value(0)["ctl"],
        json!({"ctl": "setting", "target": "pace.MAX", "sole": true})
    );
    // the control: a locked key is set by a PR, so it has no editor
    assert_eq!(value(1)["v"], "locked");
    assert!(value(1).get("ctl").is_none());
    assert_eq!(table["rows"][0]["key"], "pace.MAX");
    assert_eq!(parts.last().unwrap()["kind"], "keys");
}

#[test]
fn a_note_follows_its_table_and_a_quiet_key_adds_none() {
    let rows = [item(
        "dispatch.FILL",
        "int",
        "settings end dispatch.FILL drops it",
        "warn",
    )];
    let kept: Vec<&SettingRow> = rows.iter().collect();
    let parts = serde_json::to_value(keys(&kept, None)).unwrap();
    let cols: Vec<&str> = parts[0]["cols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        cols,
        ["setting", "section", "value", "source", "by", "since", "key"]
    );
    assert_eq!(
        parts[1]["runs"][0]["text"]["text"],
        "dispatch.FILL: settings end dispatch.FILL drops it"
    );
    assert_eq!(parts[1]["runs"][0]["tone"], "warn");
    // the control: a key with no note adds no line
    let quiet = [item("dispatch.MAX", "int", "", "ok")];
    let kept: Vec<&SettingRow> = quiet.iter().collect();
    assert_eq!(keys(&kept, None).len(), 1);
}

#[test]
fn an_unread_registry_says_why_and_nothing_else() {
    let page = Page {
        error: Some(Shown::note("settings: boom")),
        ..Page::default()
    };
    let v = json_of(&fleet(&page, &[], None));
    assert_eq!(v["parts"].as_array().unwrap().len(), 1);
    assert_eq!(v["parts"][0]["runs"][0]["tone"], "bad");
}

fn hold(resource: &str, can_release: bool) -> HoldRow {
    HoldRow {
        resource: resource.into(),
        reason: Shown::note("deploy window"),
        can_release,
        level: "ok",
        ..HoldRow::default()
    }
}

#[test]
fn switches_name_the_held_stages_and_release_only_what_may_be() {
    let rows = vec![hold("dispatch", true), hold("claim:ar-1", false)];
    let live = Live {
        holds: Holds {
            rows: rows.clone(),
            on_flow: vec!["promote".into()],
            ..Holds::default()
        },
        mode: Mode {
            mode: "quiet".into(),
            level: "low".into(),
            by: "hand".into(),
            off_clock: true,
            ..Mode::default()
        },
    };
    let kept: Vec<&HoldRow> = rows.iter().collect();
    let v = serde_json::to_value(switches(&live, &kept, None)).unwrap();
    assert_eq!(v[0]["head"]["tone"], "warn", "a mode set by hand warns");
    assert_eq!(v[0]["parts"][1]["runs"][0]["tone"], "warn");
    assert!(
        v[1]["parts"][0]["runs"][2]["text"]["text"] == "Held now: promote.",
        "{v}"
    );
    let cells = |r: usize| v[2]["parts"][1]["rows"][r]["cells"][5].clone();
    assert_eq!(cells(0)["ctl"]["ctl"], "hold-release");
    assert!(cells(1).get("ctl").is_none());
    assert_eq!(v[2]["head"]["count"], "2");
}

#[test]
fn a_standing_hold_a_search_hides_still_warns_the_switches_head() {
    let stuck = HoldRow {
        level: "warn",
        ..hold("gpu", true)
    };
    let live = |rows: Vec<HoldRow>| Live {
        holds: Holds {
            rows,
            ..Holds::default()
        },
        mode: Mode::default(),
    };
    // the search kept no row: the head reads every hold, not the cut
    let v = serde_json::to_value(switches(&live(vec![stuck]), &[], None)).unwrap();
    assert_eq!(v[0]["head"]["tone"], "warn", "{v}");
    let calm = serde_json::to_value(switches(&live(vec![hold("gpu", true)]), &[], None)).unwrap();
    assert_eq!(calm[0]["head"]["tone"], "plain");
}
