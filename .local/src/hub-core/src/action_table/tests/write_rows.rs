//! The queue and settings write rows: item-add, build-queue, item-bump, setting-set, setting-end, project-switch, machine-mode, flag-set.

use super::hold_rows::ran;
use super::*;

/// `settings --json` with one int key and its window, as `settings::read` parses it.
const SETTINGS: &str = r#"{"now":1795516600,"window_max_days":7,"overrides":"/x",
  "settings":[{"key":"pace.EXAMPLE_PCT","group":"pace","type":"int","value":300,"default":400,
    "source":"window","until":1795586400,"min":0,"max":1000}],
  "schedule":[{"key":"pace.EXAMPLE_PCT","value":300,"from":1795516000,"until":1795586400,
    "by":"agent-web","state":"in_force"}]}"#;

/// `app-flags --json` with one plain flag, one guarded and one that is not a switch.
const FLAGS: &str = r#"{"repo":"o/r","ref":"master","links":[],"apps":[{"app":"a","path":"apps/a/flags.properties",
  "flags":[{"name":"X_ENABLED","value":"true","confirm":false},{"name":"AUTH_DISABLED","value":"false","confirm":true},
    {"name":"MODE","value":"fast","confirm":false}]}]}"#;

const MODES: &str =
    r#"{"mode":"quiet","modes":[{"name":"full","level":"high"},{"name":"quiet","level":"low"}]}"#;

/// Answers the two reads the setting and mode rows make first, and records every other command.
struct Reads(RefCell<Vec<String>>);

impl Runner for Reads {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        match argv.join(" ").as_str() {
            "settings --json" => Ok(SETTINGS.into()),
            "machine-mode --json" => Ok(MODES.into()),
            "app-flags --json" => Ok(FLAGS.into()),
            said => {
                self.0.borrow_mut().push(said.into());
                Ok(String::new())
            }
        }
    }
}

fn read_first(
    name: &str,
    kv: &[(&str, &str)],
    confirmed: bool,
) -> (Result<String, String>, Vec<String>) {
    let fake = Reads(RefCell::new(vec![]));
    let ctx = Ctx {
        gather,
        ..Ctx::new(&fake)
    };
    let r = run(&find(name).unwrap(), &args(kv), confirmed, &ctx).map_err(String::from);
    let said = fake.0.borrow().clone();
    (r, said)
}

#[test]
fn a_task_from_the_human_is_queued_with_no_confirm_and_its_text_may_run_lines() {
    let (r, said) = ran(
        "item-add",
        &[
            ("project", "dotfiles"),
            ("task", "fix the bar\nand the baz"),
        ],
        false,
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        ["agent-queue add --from human --project dotfiles --mode oneshot --priority high -- fix the bar\nand the baz"]
    );
    let (r, said) = ran(
        "item-add",
        &[
            ("project", "lab"),
            ("mode", "job"),
            ("run", "lab-sync all"),
            ("after", "a-1"),
        ],
        false,
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        ["agent-queue add --from human --project lab --mode job --priority high --after a-1 --run lab-sync all"]
    );
    assert_eq!(audit_action(&find("item-add").unwrap()), "item.added");
}

#[test]
fn a_build_is_queued_as_the_games_job_and_a_form_not_ready_runs_nothing() {
    let (r, said) = ran(
        "build-queue",
        &[("action", "cut"), ("version", "0.5.6"), ("when", "night")],
        false,
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        ["agent-queue add --from human --project unity-core-playground --mode job --priority normal --run game-build cut 0.5.6 --tags night hold/unity"]
    );
    assert_eq!(audit_action(&find("build-queue").unwrap()), "build.queued");
    // negative control: a version that is not one is refused in the form's words, and nothing runs
    let (r, said) = ran(
        "build-queue",
        &[("action", "cut"), ("version", "0.5")],
        false,
    );
    assert!(r.unwrap_err().contains("X.Y.Z"));
    assert!(said.is_empty());
    // a value the table's word check would refuse in generic words is the form's too
    let (r, _) = ran(
        "build-queue",
        &[("action", "cut"), ("version", "1.2.3 x")],
        false,
    );
    assert!(r.unwrap_err().contains("X.Y.Z"));
}

#[test]
fn an_add_the_writer_or_the_params_refuse_runs_nothing() {
    let refused: [&[(&str, &str)]; 5] = [
        // a job with no run
        &[("project", "lab"), ("mode", "job")],
        // a control character in the task
        &[("project", "lab"), ("task", "x\u{7}y")],
        // no project
        &[("task", "x")],
        // a board row is not the add's to file
        &[("project", "lab"), ("task", "x"), ("row", "ar-1")],
        // a dependency that is not a slug
        &[("project", "lab"), ("task", "x"), ("after", "a;b")],
    ];
    for kv in refused {
        let (r, said) = ran("item-add", kv, false);
        assert!(r.is_err(), "{kv:?}");
        assert!(said.is_empty(), "{kv:?} ran {said:?}");
    }
    // negative control: the same row with a task runs
    assert!(ran("item-add", &[("project", "lab"), ("task", "x")], false)
        .0
        .is_ok());
}

#[test]
fn a_priority_is_set_on_a_slug_and_a_bad_one_is_refused() {
    let (r, said) = ran(
        "item-bump",
        &[("target", "a-1"), ("priority", "urgent")],
        false,
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, ["agent-queue bump a-1 urgent"]);
    for kv in [
        [("target", "a-1"), ("priority", "soon")],
        [("target", "-a"), ("priority", "low")],
    ] {
        let (r, said) = ran("item-bump", &kv, false);
        assert!(r.is_err() && said.is_empty(), "{kv:?}");
    }
    assert_eq!(audit_action(&find("item-bump").unwrap()), "item.bumped");
}

#[test]
fn a_setting_is_set_and_ended_after_a_confirm_against_the_registry() {
    const B: &str = "pace.EXAMPLE_PCT";
    let set = [("target", B), ("value", "200"), ("until", "@1795586400")];
    let (r, said) = read_first("setting-set", &set, false);
    assert!(r.is_err() && said.is_empty(), "set ran unconfirmed");
    let (r, said) = read_first("setting-set", &set, true);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, [format!("settings set {B} 200 --until @1795586400")]);
    // over the key's max: the registry read refuses it
    let (r, said) = read_first("setting-set", &[("target", B), ("value", "5000")], true);
    assert!(r.is_err() && said.is_empty(), "{said:?}");

    let (r, said) = read_first(
        "setting-end",
        &[("target", B), ("from", "1795516000")],
        true,
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, [format!("settings end {B} @1795516000")]);
    let (r, said) = read_first("setting-end", &[("target", B), ("from", "soon")], true);
    assert!(r.is_err() && said.is_empty(), "{said:?}");
    assert_eq!(audit_action(&find("setting-set").unwrap()), "setting.set");
    assert_eq!(audit_action(&find("setting-end").unwrap()), "setting.ended");
}

#[test]
fn a_project_switch_sets_one_notes_index_field() {
    let kv = [
        ("profile", "home"),
        ("target", "demo"),
        ("field", "inbox"),
        ("value", "on"),
    ];
    assert!(ran("project-switch", &kv, false).0.is_err());
    let (r, said) = ran("project-switch", &kv, true);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        ["notes projects --inbox demo --profile home --set on"]
    );
    let (r, said) = ran(
        "project-switch",
        &[
            ("profile", "home"),
            ("target", "demo"),
            ("field", "colour"),
            ("value", "on"),
        ],
        true,
    );
    assert!(r.is_err() && said.is_empty(), "{said:?}");
    assert_eq!(
        audit_action(&find("project-switch").unwrap()),
        "project.switched"
    );
}

#[test]
fn the_machine_mode_is_one_it_lists_auto_or_an_undo_of_a_named_switch() {
    let cases: [(&[(&str, &str)], &str); 3] = [
        (&[("mode", "full")], "machine-mode full"),
        (&[("mode", "auto")], "machine-mode auto"),
        (
            &[("mode", "undo"), ("at", "1795516000")],
            "machine-mode undo 1795516000",
        ),
    ];
    for (kv, want) in cases {
        let (r, said) = read_first("machine-mode", kv, true);
        assert!(r.is_ok(), "{kv:?}: {r:?}");
        assert_eq!(said, [want]);
    }
    for kv in [&[("mode", "turbo")][..], &[("mode", "undo")][..]] {
        let (r, said) = read_first("machine-mode", kv, true);
        assert!(r.is_err() && said.is_empty(), "{kv:?}");
    }
    assert_eq!(
        audit_action(&find("machine-mode").unwrap()),
        "setting.mode-set"
    );
}

#[test]
fn a_flag_flips_only_confirmed_and_the_rows_confirm_is_a_guarded_flags() {
    let off = [("target", "a/X_ENABLED"), ("value", "false")];
    let (r, said) = read_first("flag-set", &off, false);
    assert!(
        r.is_err() && said.is_empty(),
        "a flip ran unconfirmed: {said:?}"
    );
    let (r, said) = read_first("flag-set", &off, true);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, ["app-flags set a X_ENABLED false"]);
    let (r, said) = read_first(
        "flag-set",
        &[("target", "a/AUTH_DISABLED"), ("value", "true")],
        true,
    );
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, ["app-flags set a AUTH_DISABLED true --confirm"]);
    for kv in [
        [("target", "a/NOPE"), ("value", "true")],
        [("target", "a/MODE"), ("value", "true")],
        [("target", "a/X_ENABLED"), ("value", "yes")],
        [("target", "X_ENABLED"), ("value", "true")],
        [("target", "b/X_ENABLED"), ("value", "true")],
    ] {
        let (r, said) = read_first("flag-set", &kv, true);
        assert!(r.is_err() && said.is_empty(), "{kv:?} ran {said:?}");
    }
    assert_eq!(audit_action(&find("flag-set").unwrap()), "flag.set");
}
