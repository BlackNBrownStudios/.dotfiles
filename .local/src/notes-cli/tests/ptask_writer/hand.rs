//! A claude session the human opened, filing an agent row: its row takes the one intake path as any
//! session's does, waiting in the outbox while inbox-triage reads it and filed under
//! triage's checks while it is off; and a game on its parent's version and a focus that ends.

use super::caller::as_writer;
use super::{
    add_as, add_from, add_human, agent, ids, ok, outbox, Home, CHECK, GOAL, HAND, SYSTEMS,
    TRIAGE_OFF,
};
use std::fs;
use std::path::PathBuf;

fn ingest(h: &Home) -> String {
    fs::read_to_string(h.0.join(".local/state/notes/ingest.jsonl")).unwrap_or_default()
}

fn stderr(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn a_hand_sessions_row_waits_for_triage_and_files_itself_while_triage_is_off() {
    let h = Home::new("hand-one-path");
    ok(&agent(
        &h,
        &["add", "fix(ui): the pause menu flickers #low #size/s"],
    ));
    let text = "fix(ui): the pause menu drops input on resume #low #size/s";
    let o = add_as(&h, &[HAND], &[], text);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(outbox(&h).contains("drops input"), "{}", outbox(&h));
    assert_eq!(ids(&h.sheet()), ["dm-1"], "nothing filed yet");
    // No flag names a review that lets a session past intake: `--checked` is unknown.
    let o = add_as(&h, &[HAND], &["--checked", "dm-1"], text);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    // With triage off the session files its own row at once: no shortlist, no exit 5.
    let text = "fix(ui): the pause menu loses focus on resume #low #size/s";
    ok(&add_as(&h, &[HAND, TRIAGE_OFF], &[], text));
    assert_eq!(ids(&h.sheet()).len(), 2, "{}", h.sheet());
    let log = ingest(&h);
    let ev = log.lines().find(|l| l.contains("loses focus")).unwrap();
    assert!(
        ev.contains(r#""why":"triage-off""#) && !ev.contains("checked"),
        "{ev}"
    );
}

#[test]
fn a_hand_session_moves_to_the_human_only_what_the_sheet_takes_and_closes_only_with_proof() {
    let h = Home::new("hand-sheet-proof");
    h.queue("");
    let docs = h.0.join(".local/src/docs");
    fs::create_dir_all(&docs).unwrap();
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/capabilities.md"),
        docs.join("capabilities.md"),
    )
    .unwrap();
    h.write_sheet(&format!(
        "- [ ] fix(ui): bare #size/s #owner/agent <!-- id:dm-1 -->\n  {GOAL}\n  {CHECK}\n\
         - [ ] fix(ui): keyed #size/s #owner/agent <!-- id:dm-2 -->\n  {GOAL}\n  {CHECK}\n  capability: physical\n"
    ));
    let run = |args: &[&str]| {
        let mut c = h.bare_cmd(&[&["ptask", "demo"], args].concat());
        as_writer(&mut c, &[HAND]);
        fleet_base::output(&mut c).unwrap()
    };
    // The human sheet takes a row that names what only the human can do, and no other.
    let o = run(&["owner", "dm-1", "human"]);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(stderr(&o).contains("no `capability: <key>` line"));
    ok(&run(&["owner", "dm-2", "human"]));
    // A row closes with its proof, and stays open without one.
    let before = h.sheet();
    let o = run(&["--owner", "agent", "done", "dm-1"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("done needs proof"), "{}", stderr(&o));
    assert_eq!(h.sheet(), before);
    ok(&run(&[
        "--owner", "agent", "done", "dm-1", "--proof", "pr:9",
    ]));
    assert_ne!(h.sheet(), before);
}

#[test]
fn a_hand_session_files_no_row_without_a_priority_and_no_standing_epic() {
    let h = Home::new("hand-refusals");
    h.systems(Some(SYSTEMS));
    let o = add_as(
        &h,
        &[HAND, TRIAGE_OFF],
        &[],
        "fix(ui): the pause menu flickers #size/s",
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("rules/priority.md"), "{}", stderr(&o));
    let o = add_human(&h, &[HAND, TRIAGE_OFF], "epic(ui): ui to standard");
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("standing epic"), "{}", stderr(&o));
    assert!(ids(&h.sheet()).is_empty() && ids(&h.sheet()).is_empty());
    // A person's terminal keeps its old freedom: no priority needed.
    ok(&add_as(&h, &[], &[], "fix(ui): typed by a person #size/s"));
}

#[test]
fn an_epic_names_a_system_of_its_project_or_is_refused() {
    let h = Home::new("hand-epic-system");
    h.systems(Some(SYSTEMS));
    let own = [HAND, TRIAGE_OFF];
    for text in [
        "epic(views): no such system",
        "epic(menu): an alias, not the id",
    ] {
        let o = add_human(&h, &own, text);
        assert_eq!(o.status.code(), Some(1), "{text}");
        let err = stderr(&o);
        assert!(
            err.contains("names no system of demo") && err.contains("ui, docs"),
            "{err}"
        );
    }
    assert!(ids(&h.sheet()).is_empty(), "{}", h.sheet());
    // An epic takes no priority from a session: it ranks as its most urgent open row.
    let o = add_human(&h, &own, "epic(docs): every page has an owner #low");
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("ranks as its most urgent open row"),
        "{}",
        stderr(&o)
    );
    ok(&add_human(&h, &own, "epic(docs): every page has an owner"));
    assert!(
        h.sheet().contains("epic(docs): every page has an owner"),
        "{}",
        h.sheet()
    );
    // While triage reads the outbox, any session's epic waits there before a system is looked up.
    for env in [&[HAND][..], &[("AGENT_QUEUE_ITEM", "ar-9")][..]] {
        let o = add_human(&h, env, "epic(views): proposed");
        assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    }
}

#[test]
fn a_hand_sessions_want_and_plan_phase_take_the_one_path() {
    let h = Home::new("hand-want");
    let want = |env: &[(&str, &str)], text: &str| add_as(&h, env, &["--want", "human"], text);
    // While triage reads the outbox, the want rides on the line and the row waits.
    let o = want(
        &[HAND],
        "fix(ui): asked for while triage reads #low #size/s",
    );
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    // While it is off, the session files the row itself and the want stamps it.
    ok(&want(
        &[HAND, TRIAGE_OFF],
        "fix(ui): asked for by hand #low #size/s",
    ));
    assert!(
        h.sheet()
            .lines()
            .any(|l| l.contains("asked for by hand") && l.contains("#requested")),
        "{}",
        h.sheet()
    );
    // The hand session's `agent-queue add --plan` phase takes the same path as a queue item's:
    // filed at once, whether triage reads the outbox or not, while notes-admit-plan-phase is on.
    // Never exit 4, 5 or 6.
    let phase = |env: &[(&str, &str)], text: &str| {
        let mut env = env.to_vec();
        env.push(("AQ_ITEM_PLAN", "/tmp/plan.md"));
        add_from(
            &h,
            "agent-queue",
            &env,
            &["--owner", "agent"],
            &["--origin", "plan"],
            text,
        )
    };
    for (env, text) in [
        (&[HAND][..], "feat(ui): a hand plan's phase #size/s"),
        (
            &[("AGENT_QUEUE_ITEM", "ar-9")][..],
            "feat(ui): an item's plan phase #size/s",
        ),
        (&[HAND, TRIAGE_OFF][..], "feat(ui): a plan's phase #size/s"),
    ] {
        ok(&phase(env, text));
    }
    assert_eq!(ids(&h.sheet()).len(), 4, "{}", h.sheet());
}

/// This HOME with a second project, `game`, that the registry versions from `demo` (it has
/// `buildTags` and `demo` a `tagGlob`), one human row and one agent row; `own` is the game
/// sheet's own `Version:` line, or "" for none.
fn with_game(h: &Home, own: &str) -> PathBuf {
    let game = h.0.join("notes/projects/current/game");
    fs::create_dir_all(&game).unwrap();
    fs::write(
        h.0.join("notes/projects/index.md"),
        "## Current\n- [[projects/current/demo/summary|demo]]\n- [[projects/current/game/summary|game]]\n",
    )
    .unwrap();
    fs::write(game.join("summary.md"), "# game\n").unwrap();
    fs::write(
        game.join("README.md"),
        format!(
            "# game #alpha\n{own}\n## Tasks\n- [ ] feat(ui): a game row #size/s <!-- id:gm-1 -->\n\
             - [ ] fix(ui): a game agent row #size/s #owner/agent <!-- id:gm-2 -->\n"
        ),
    )
    .unwrap();
    fs::write(
        h.0.join("map.json"),
        r#"{"trackers": {"demo": {"type": "game", "code": "dm", "tagGlob": "v*"},
            "game": {"type": "game", "code": "gm", "repo": "demo", "buildTags": ["v*-game*"]}}}"#,
    )
    .unwrap();
    game
}

#[test]
fn a_game_with_no_version_of_its_own_is_on_its_parents_version_and_window() {
    let h = Home::new("one-version");
    with_game(&h, "");
    // Its open version is the parent's, and its head tags are still read off its README.
    let out = h.run(&["projects"]);
    ok(&out);
    let list = String::from_utf8_lossy(&out.stdout).into_owned();
    let game_line = list
        .lines()
        .find(|l| l.starts_with("game\t"))
        .unwrap_or_default();
    assert!(game_line.ends_with("\tv0.1.0"), "{list}");
    let out = h.run(&["projects", "--stage", "game"]);
    ok(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "alpha");
    // The stats name the parent, which is how wave-roll and fleet-bench know not to cut it.
    let out = h.run(&["projects", "--stats", "--json"]);
    ok(&out);
    let stats = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(stats.contains(r#""version_parent":"demo""#), "{stats}");
    // `--dirs` lists the same projects, and where each is, with none of the counts.
    let array = |args: &[&str]| -> Vec<serde_json::Value> {
        let out = h.run(args);
        ok(&out);
        serde_json::from_slice(&out.stdout).expect("a JSON array")
    };
    let place = |v: &serde_json::Value| serde_json::json!({"profile": v["profile"], "name": v["name"], "dir": v["dir"]});
    let counted = array(&["projects", "--stats", "--json"]);
    let dirs = array(&["projects", "--dirs", "--json"]);
    assert!(dirs.len() > 1, "{dirs:?}");
    assert_eq!(dirs, counted.iter().map(place).collect::<Vec<_>>());
    let one = array(&["projects", "--dirs", "game", "--json"]);
    assert_eq!(one.len(), 1, "{one:?}");
    assert_eq!(one[0]["name"], "game");
    assert!(array(&["projects", "--dirs", "nosuch", "--json"]).is_empty());
    // A game has no window of its own to commit.
    let out = h.run(&["projects", "--commit", "game"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("demo's window"));
    // The parent's window commits the game's agent row beside its own.
    ok(&h.run(&["projects", "--commit", "demo"]));
    let note =
        fs::read_to_string(h.0.join("notes/projects/current/demo/sprints/v0.1.0.md")).unwrap();
    assert!(note.contains("id:gm-2"), "{note}");
}

#[test]
fn a_game_its_parent_versions_declares_itself_on_its_readme() {
    let h = Home::new("front-page");
    // notes prints the canonical path, so compare against it.
    let game = fs::canonicalize(with_game(&h, "")).unwrap();
    let front = |h: &Home| {
        let out = h.run(&["projects", "--front-page", game.to_str().unwrap()]);
        ok(&out);
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // The README has no `Version:` line, and its stage tag is still the one the shell reads.
    assert_eq!(front(&h), game.join("README.md").display().to_string());
    // NEGATIVE CONTROL: with no version parent in the registry, the same README is no sheet,
    // and the project declares itself on its summary.
    fs::write(
        h.0.join("map.json"),
        r#"{"trackers": {"demo": {"type": "game", "code": "dm", "tagGlob": "v*"},
            "game": {"type": "game", "code": "gm"}}}"#,
    )
    .unwrap();
    assert_eq!(front(&h), game.join("summary.md").display().to_string());
}

#[test]
fn a_game_that_keeps_its_own_version_stays_out_of_its_parents_window() {
    // NEGATIVE CONTROL for the test above: a game sheet still carrying a `Version:` line is
    // its own number until it is migrated, so nothing reads it twice.
    let h = Home::new("own-version");
    with_game(&h, "Version: v2.1.7\n");
    let out = h.run(&["projects"]);
    let list = String::from_utf8_lossy(&out.stdout).into_owned();
    let game_line = list
        .lines()
        .find(|l| l.starts_with("game\t"))
        .unwrap_or_default();
    assert!(game_line.ends_with("\tv2.1.7"), "{list}");
    let out = h.run(&["projects", "--stats", "--json"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""version_parent":null"#));
    ok(&h.run(&["projects", "--commit", "demo"]));
    let note =
        fs::read_to_string(h.0.join("notes/projects/current/demo/sprints/v0.1.0.md")).unwrap();
    assert!(!note.contains("id:gm-2"), "{note}");
}

#[test]
fn a_new_game_row_from_a_session_waits_for_the_next_window_of_a_focus_parent() {
    let h = Home::new("game-freeze");
    let game = with_game(&h, "");
    fs::write(
        h.0.join("notes/projects/current/demo/README.md"),
        "# demo\nVersion: v0.1.0 #prio/focus\nFocus until: 2099-01-01 00:00 +0000\n\n## Inbox\n\n## Tasks\n",
    )
    .unwrap();
    ok(&h.run(&["projects", "--commit", "demo"]));
    let mut c = h.cmd(&["ptask", "game", "add", "fix(ui): a later game bug #low"]);
    as_writer(&mut c, &[("AGENTCTL_NAME", "inbox-triage")]);
    ok(&fleet_base::output(&mut c).unwrap());
    let sheet = fs::read_to_string(game.join("README.md")).unwrap();
    let row = sheet
        .lines()
        .find(|l| l.contains("a later game bug"))
        .unwrap_or_default();
    assert!(row.contains("#v0.1.1"), "{sheet}");
}

/// A focus is a short push: `--set focus` records its end on a `Focus until:` head line
/// (`--hours`, default 4), `--set normal` drops the tag and the line, and a focus
/// whose end has passed, or that has none, is not listed by `--prios`. The retired ladder words
/// are refused.
#[test]
fn a_focus_ends_on_its_hours_and_then_reads_as_none() {
    let h = Home::new("focus-until");
    let readme = h.0.join("notes/projects/current/demo/README.md");
    ok(&h.run(&[
        "projects", "--prio", "demo", "--set", "focus", "--hours", "2",
    ]));
    let sheet = fs::read_to_string(&readme).unwrap();
    assert!(
        sheet.contains("Version: v0.1.0 #prio/focus\nFocus until: "),
        "{sheet}"
    );
    let prios = String::from_utf8(h.run(&["projects", "--prios"]).stdout).unwrap();
    assert!(prios.contains("demo\tfocus"), "{prios}");
    // Its end passed: the tag stays on the page, the read lists nothing.
    let line = sheet
        .lines()
        .find(|l| l.starts_with("Focus until:"))
        .unwrap();
    fs::write(
        &readme,
        sheet.replace(line, "Focus until: 2020-01-01 00:00 +0000"),
    )
    .unwrap();
    let prios = String::from_utf8(h.run(&["projects", "--prios"]).stdout).unwrap();
    assert!(!prios.contains("demo"), "{prios}");
    // NEGATIVE CONTROL: a bare tag with no end is no focus either.
    fs::write(
        &readme,
        "# demo\nVersion: v0.1.0 #prio/focus\n\n## Inbox\n\n## Tasks\n",
    )
    .unwrap();
    let prios = String::from_utf8(h.run(&["projects", "--prios"]).stdout).unwrap();
    assert!(!prios.contains("demo"), "{prios}");
    // normal drops the tag and the end; the retired ladder words write nothing.
    ok(&h.run(&["projects", "--prio", "demo", "--set", "focus"]));
    for retired in ["high", "low"] {
        let o = h.run(&["projects", "--prio", "demo", "--set", retired]);
        assert!(!o.status.success(), "--set {retired} is refused");
        assert!(String::from_utf8_lossy(&o.stderr).contains("retired"));
    }
    assert!(fs::read_to_string(&readme).unwrap().contains("#prio/focus"));
    ok(&h.run(&["projects", "--prio", "demo", "--set", "normal"]));
    let sheet = fs::read_to_string(&readme).unwrap();
    assert!(
        !sheet.contains("Focus until:") && !sheet.contains("#prio/"),
        "{sheet}"
    );
    assert!(!h
        .run(&["projects", "--prio", "demo", "--set", "normal", "--hours", "2"])
        .status
        .success());
    assert!(!h.run(&["projects", "--hours", "2"]).status.success());
    // A read with hours is no write, and a focus shorter than a minute is none.
    assert!(!h
        .run(&["projects", "--prio", "demo", "--hours", "2"])
        .status
        .success());
    assert!(!h
        .run(&["projects", "--prio", "demo", "--set", "focus", "--hours", "0.001"])
        .status
        .success());
}

/// `--hours` has no cap; an end past the calendar is an error, not a panic.
#[test]
fn a_focus_of_any_length_is_taken_up_to_the_calendar() {
    let h = Home::new("focus-long");
    ok(&h.run(&[
        "projects", "--prio", "demo", "--set", "focus", "--hours", "30",
    ]));
    let o = h.run(&[
        "projects", "--prio", "demo", "--set", "focus", "--hours", "1e12",
    ]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("past the calendar"),
        "{err}"
    );
}

/// The fixture admission table with `id` turned off, written into this HOME; its path.
fn admission_off(h: &Home, id: &str) -> String {
    let mut table: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(super::caller::ADMISSION_FILE).unwrap()).unwrap();
    for r in table["exemptions"].as_array_mut().expect("admission rows") {
        if r["id"] == id {
            r["active"] = serde_json::Value::Bool(false);
        }
    }
    let off = h.0.join("admission-off.json");
    fs::write(&off, serde_json::to_string(&table).unwrap()).unwrap();
    off.to_string_lossy().into_owned()
}

#[test]
fn agent_lands_record_row_of_a_merged_pr_files_at_once_or_not_at_all() {
    let h = Home::new("hand-landed");
    let land = |script: &str, env: &[(&str, &str)], text: &str| {
        add_from(
            &h,
            script,
            env,
            &["--owner", "agent"],
            &["--origin", "agent-land", "--detail", "item: s1"],
            text,
        )
    };
    // While notes-admit-landed is on, agent-land's row of a PR it merged for a rowless item is
    // filed at once, whether triage reads the outbox or not: no outbox, no cause.
    for (env, text) in [
        (&[HAND][..], "test(ui): session fix #high #size/s"),
        (
            &[("AGENT_QUEUE_ITEM", "s1")][..],
            "test(ui): item fix #high #size/s",
        ),
        (
            &[HAND, TRIAGE_OFF][..],
            "test(ui): triage off #high #size/s",
        ),
    ] {
        ok(&land("agent-land", env, text));
    }
    assert_eq!(ids(&h.sheet()).len(), 3, "{}", h.sheet());
    assert!(outbox(&h).is_empty(), "{}", outbox(&h));
    // NEGATIVE CONTROL: a script not named agent-land does not vouch for the origin, so its row
    // waits in the outbox as any session's does.
    let o = land(
        "other",
        &[HAND],
        "test(ui): forged landed row #high #size/s",
    );
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    // With the row off the add is refused and nothing is written: an outbox line would be filed
    // later as an open row agent-land never closes.
    let off = admission_off(&h, "notes-admit-landed");
    let o = land(
        "agent-land",
        &[HAND, ("AGENT_ADMISSION_FILE", off.as_str())],
        "test(ui): landed while the row is off #high #size/s",
    );
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("notes-admit-landed is off"),
        "{}",
        stderr(&o)
    );
    assert_eq!(ids(&h.sheet()).len(), 3, "{}", h.sheet());
    assert!(
        !outbox(&h).contains("while the row is off"),
        "{}",
        outbox(&h)
    );
}

/// A session that runs `fleet-triage triage` by hand files each red under fleet-bench's name and
/// cause: fleet-triage vouches for the name it files by. It refused every row with "--cause needs a
/// named writer", so the pass read FAILED (ar-12480).
#[test]
fn a_session_running_fleet_triage_files_its_reds_as_fleet_bench() {
    let h = Home::new("hand-triage");
    let red = |script: &str, origin: &str, text: &str| {
        add_from(
            &h,
            script,
            &[HAND],
            &["--owner", "agent"],
            &["--origin", origin, "--cause", "check.watch:demo"],
            text,
        )
    };
    let text = "check(watch): demo tripped since 2027-01-01 #high #why/runtime-fault #size/s";
    let o = red("fleet-triage", "fleet-bench", text);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    let ob = outbox(&h);
    assert!(
        ob.contains("cause:check.watch:demo") && ob.contains("origin:fleet-bench"),
        "{ob}"
    );
    // NEGATIVE CONTROL: no other script takes the name, and fleet-triage takes no other.
    for (script, origin) in [("other", "fleet-bench"), ("fleet-triage", "agent-land")] {
        let o = red(script, origin, text);
        assert!(!o.status.success(), "{script} as {origin}");
        assert!(stderr(&o).contains("named writer"), "{}", stderr(&o));
    }
}
