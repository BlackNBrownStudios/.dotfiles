use super::*;
use fleet_base::json;
use fleet_base::test_util::{write, Scratch};

const HOST: &str = "git.example.test";

fn v(s: &str) -> Value {
    json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
}

fn names() -> Harnesses {
    Harnesses::new(v(
        r#"{"harnesses":{"claude-lazer":{"launcher":"claude-lazer"},"glm":{"launcher":"claude-lazer"},"opencode-go":{"launcher":"opencode"}}}"#,
    ))
}

fn keys() -> StoreKeys {
    let map = v(r#"{"trackers":{"audio":{"forgejo":"o/Audio"},"gh":{"github":"o/r"}}}"#);
    StoreKeys::of(HOST.to_string(), &map)
}

fn joined(row: &str, item: &str, roadmap: &str) -> Value {
    let mut r = v(row);
    join(&mut r, &v(item), &v(roadmap), &keys(), &names());
    r
}

#[test]
fn a_harness_is_what_the_row_says_else_the_last_rows_else_the_items() {
    let of = |row: &str, item: &str| names().of(&v(row), &v(item));
    assert_eq!(of(r#"{"harness":"codex"}"#, "{}"), "codex");
    let prior = r#"{"prior_harness":"claude-lazer"}"#;
    assert_eq!(of(prior, r#"{"agent":"claude"}"#), "claude-lazer");
    assert_eq!(of("{}", "null"), "claude");
    // only a Claude session gets this far, so neither source can make it another CLI's
    assert_eq!(of("{}", r#"{"agent":"codex"}"#), "claude");
    assert_eq!(of("{}", r#"{"agent":"opencode-go"}"#), "claude");
    assert_eq!(of(r#"{"prior_harness":"codex"}"#, "{}"), "claude");
}

#[test]
fn a_gateway_agent_counts_only_under_the_config_dir_a_gateway_run_uses() {
    let of = |row: &str| names().of(&v(row), &v(r#"{"agent":"glm"}"#));
    assert_eq!(of("{}"), "glm");
    let under = |dir: &str| format!(r#"{{"transcript":"/h/{dir}/projects/p/s.jsonl"}}"#);
    assert_eq!(of(&under(".claude")), "glm");
    assert_eq!(of(&under(".claude-work")), "claude");
    assert_eq!(of(r#"{"account":"claude-work"}"#), "claude");
}

#[test]
fn class_and_system_come_from_the_first_row_that_says_one_else_the_last_observation() {
    let item =
        r#"{"refs":[{"row":"p:1","type":""},{"row":"p:2","type":"fix"},{"row":"p:3","type":""}]}"#;
    let roadmap = r#"{"p:1":{"size":null,"kind":null,"area":null},"p:2":{"size":"m","kind":"","area":""},"p:3":{"size":"s","kind":"feat","area":"queue"}}"#;
    let r = joined("{}", item, roadmap);
    assert_eq!(r.at("class").to_json(), r#"{"size":"m","kind":"fix"}"#);
    assert_eq!(r.at("system").text(), "queue");
    let prior = r#"{"prior_class":{"size":"l","kind":"fix"},"prior_system":"board"}"#;
    let r = joined(prior, "null", "{}");
    assert_eq!(r.at("class").to_json(), r#"{"size":"l","kind":"fix"}"#);
    assert_eq!(r.at("system").text(), "board");
    assert_eq!(r.at("items").to_json(), "[]");
}

#[test]
fn credited_prs_join_the_rows_own_once_a_mapped_forgejo_repo_under_its_host() {
    let row = r#"{"prs":[{"repo":"o/r","number":1}],"queue_landed":["o/r#1","o/audio#2"],"prior_landed":["o/r#9"]}"#;
    let r = joined(row, r#"{"landed":["o/audio#2"],"pr":"o/r#5"}"#, "{}");
    assert_eq!(
        r.at("prs").to_json(),
        r#"[{"repo":"o/r","number":1},{"repo":"git.example.test/o/audio","number":2}]"#
    );
    assert_eq!(
        r.at("landed").to_json(),
        r##"["o/audio#2","o/r#1","o/r#9"]"##
    );
    // the brief's PR is a headless run's only: a sandboxed one reaches no forge to print it
    let r = joined(r#"{"harness":"agy"}"#, r#"{"pr":"o/r#5"}"#, "{}");
    assert_eq!(r.at("prs").to_json(), r#"[{"repo":"o/r","number":5}]"#);
}

#[test]
fn a_missing_project_map_maps_nothing_and_an_unreadable_one_is_refused() {
    let dir = Scratch::new("join-map");
    let none = StoreKeys::load(&dir.0.join("none.json")).unwrap();
    assert_eq!(none.key("o/audio"), "o/audio");
    let file = dir.0.join("map.json");
    write(&file, "not json");
    assert!(StoreKeys::load(&file).is_err());
    let map = r#"{"forges":{"forgejo":"git.example.test"},"trackers":{"a":{"forgejo":"o/audio"}}}"#;
    write(&file, map);
    let some = StoreKeys::load(&file).unwrap();
    assert_eq!(some.key("o/audio"), format!("{HOST}/o/audio"));
    assert_eq!(some.key("o/r"), "o/r");
    assert_eq!(some.key("h/o/audio"), "h/o/audio");
}
