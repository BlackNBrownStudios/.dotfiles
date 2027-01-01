use super::*;

#[test]
fn edit_text_keeps_the_parent_and_refuses_another() {
    let v = vault(
        "parent",
        "",
        "- [ ] fix(ui): the menu flickers #high #of/sc-9 <!-- id:sc-1 -->\n",
    );
    let one = Pick::Id("sc-1".into());
    let w = Writer::of(None, None, None, None, &[], false);
    let go = |text: &str| {
        retext(
            &v.p,
            &v.log,
            "scratch",
            &one,
            Some(text),
            None,
            &[],
            false,
            None,
            Lane::Human,
            &w,
        )
    };
    // nc-108: the same link retyped lands once
    go("fix(ui): the menu blinks #of/sc-9").unwrap();
    let sheet = v.read();
    assert_eq!(sheet.matches("#of/sc-9").count(), 1, "{sheet}");
    // a different parent is refused, not dropped in silence
    let err = go("fix(ui): the menu blinks #of/sc-4")
        .unwrap_err()
        .to_string();
    assert!(err.contains("--remove of/sc-9 --add of/sc-4"), "{err}");
    assert_eq!(v.read(), sheet, "nothing was edited");
}

#[test]
fn row_writes_leave_a_record_with_id_words_and_lane() {
    let v = vault(
        "record",
        "",
        "- [ ] fix(ui): the menu flickers #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): the sound is late #low <!-- id:sc-2 -->\n",
    );
    let one = Pick::Id("sc-1".into());
    let new = Some("fix(ui): the menu blinks #high");
    retext(
        &v.p,
        &v.log,
        "scratch",
        &one,
        new,
        None,
        &[],
        false,
        None,
        Lane::Human,
        &Writer::of(None, None, None, None, &[], false),
    )
    .unwrap();
    let details = ["seen on the pause screen".to_string()];
    retext(
        &v.p,
        &v.log,
        "scratch",
        &one,
        None,
        None,
        &details,
        false,
        None,
        Lane::Human,
        &Writer::of(None, None, None, None, &[], false),
    )
    .unwrap();
    done(
        &v.p,
        &v.log,
        "scratch",
        &one,
        Some("pr:7"),
        None,
        None,
        Lane::Human,
        None,
    )
    .unwrap();
    let two = Pick::Id("sc-2".into());
    drop(
        &v.p,
        &v.log,
        "scratch",
        &two,
        Some("stale"),
        None,
        Lane::Human,
        None,
    )
    .unwrap();
    let ev = crate::ingest::all(&v.p);
    let got: Vec<(&str, Option<&str>, &str)> = ev
        .iter()
        .map(|e| (e.action.as_str(), e.id.as_deref(), e.lane.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("edited", Some("sc-1"), "human"),
            ("detailed", Some("sc-1"), "human"),
            ("done", Some("sc-1"), "human"),
            ("dropped", Some("sc-2"), "human"),
        ]
    );
    assert!(
        ev[0].text.contains("flickers"),
        "the old words: {:?}",
        ev[0]
    );
    assert!(
        ev[0].row.as_deref().is_some_and(|r| r.contains("blinks")),
        "the new words: {:?}",
        ev[0]
    );
    assert_eq!(ev[1].why.as_deref(), Some("seen on the pause screen"));
    assert_eq!(ev[2].why.as_deref(), Some("pr:7"));
    assert_eq!(ev[3].why.as_deref(), Some("dropped: stale"));
}

// A human-sheet row that rolled off its Done window reopens from the agent note's
// `## Sheet done rows`, back onto the human sheet, and leaves the note.
#[test]
fn two_closes_with_the_same_bytes_both_reach_the_note() {
    let v = vault(
        "roll-twins",
        "",
        "- [ ] feat(ui): one #high <!-- id:sc-1 -->\n",
    );
    let sheet = v.root.join("projects/scratch/README.md");
    let note = v.root.join("projects/scratch/agent/versions/v0.1.0.md");
    let twin = "- [x] bump deps <!-- done:2026-10-01 -->";
    let content = fs::read_to_string(&sheet).unwrap() + &format!("{twin}\n{twin}\n");
    write_sheet(&sheet, &content).unwrap();
    let n = fs::read_to_string(&note).unwrap();
    assert_eq!(n.matches(twin).count(), 2, "{n}");
    assert!(!fs::read_to_string(&sheet).unwrap().contains("bump deps"));
    // the same row with an id, offered again, is written once
    let row = "- [x] fix(a): known <!-- id:sc-9 done:2026-10-01 -->";
    let content = fs::read_to_string(&sheet).unwrap() + row + "\n";
    write_sheet(&sheet, &content).unwrap();
    write_sheet(&sheet, &(fs::read_to_string(&sheet).unwrap() + row + "\n")).unwrap();
    assert_eq!(fs::read_to_string(&note).unwrap().matches(row).count(), 1);
}

#[test]
fn only_a_sheet_path_is_swept() {
    for (path, sheet) in [
        ("lab/projects/current/demo/README.md", true),
        ("lab/projects/current/demo/tasks.md", true),
        ("lab/projects/current/demo/versions/v1.0.0.md", false),
        ("lab/projects/current/demo/versions/README.md", false),
        ("lab/projects/current/demo/docs/README.md", false),
        ("lab/projects/current/demo/ideas.md", false),
    ] {
        assert_eq!(is_sheet_path(Path::new(path)), sheet, "{path}");
    }
}

#[test]
fn a_rolled_off_sheet_row_reopens_from_the_agent_note() {
    let v = vault(
        "reopen-rolled",
        "",
        "- [ ] feat(ui): one #high <!-- id:sc-1 -->\n",
    );
    let sheet = v.root.join("projects/scratch/README.md");
    let note = v.root.join("projects/scratch/agent/versions/v0.1.0.md");
    let one = Pick::Id("sc-1".into());
    done(
        &v.p,
        &v.log,
        "scratch",
        &one,
        Some("pr:7"),
        None,
        Some("2026-10-03"),
        Lane::Human,
        None,
    )
    .unwrap();
    let n = fs::read_to_string(&note).unwrap();
    assert!(
        n.contains(&format!("## {SHEET_DONE_ROWS}\n- [x] feat(ui): one")),
        "{n}"
    );
    assert!(!fs::read_to_string(&sheet).unwrap().contains("sc-1"));

    assert_eq!(
        reopen(&v.p, &v.log, "scratch", "sc-1", "wrong PR", Lane::Human).unwrap(),
        0
    );
    let s = fs::read_to_string(&sheet).unwrap();
    assert!(
        s.contains("- [ ] feat(ui): one #high <!-- id:sc-1 reopened:"),
        "{s}"
    );
    assert!(!fs::read_to_string(&note).unwrap().contains("sc-1"));
}

// NEGATIVE CONTROL: without `--on` the close carries today.
#[test]
fn done_takes_the_close_day_and_refuses_a_future_one() {
    let v = vault(
        "close-day",
        "",
        "- [ ] feat(ui): one #high <!-- id:sc-1 -->\n\
             - [ ] feat(ui): two, not done:2026-10-05 yet #high <!-- id:sc-2 -->\n\
             - [ ] feat(ui): three #high <!-- id:sc-3 -->\n",
    );
    let sheet = v.root.join("projects/scratch/README.md");
    let close = |id: &str, proof: &str, on: Option<&str>| {
        let pick = Pick::Id(id.into());
        done(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            Some(proof),
            None,
            on,
            Lane::Human,
            None,
        )
    };
    let today = done_token(chrono::Local::now().date_naive());
    close("sc-1", "pr:7", Some("2026-10-03")).unwrap();
    close("sc-2", "pr:8", None).unwrap();
    // A close older than the Done window rolls off the sheet into the agent note.
    let note = v.root.join("projects/scratch/agent/versions/v0.1.0.md");
    let read = || {
        let s = fs::read_to_string(&sheet).unwrap();
        format!("{s}{}", fs::read_to_string(&note).unwrap_or_default())
    };
    let text = read();
    assert!(
        !fs::read_to_string(&sheet).unwrap().contains("sc-1"),
        "rolled off"
    );
    assert!(text.contains("id:sc-1 done:2026-10-03 pr:7"), "{text}");
    assert!(text.contains(&format!("id:sc-2 {today} pr:8")), "{text}");
    assert!(text.contains("two, not done:2026-10-05 yet"), "{text}");
    let err = close("sc-3", "pr:9", Some("2999-01-01")).unwrap_err();
    assert!(err.to_string().contains("in the future"), "{err}");
}

/// nc-1: a row aimed at a later release sits in `## Tasks` like any other, so `edit` and
/// `drop` reach it by its exact line, its words or its id, and it keeps its release tag.
/// Seen 2026-11-04, when planned rows still sat in `## Wave` sections: an exact `edit` on a planned row said "no open task matches".
#[test]
fn edit_and_drop_reach_a_row_aimed_at_a_later_release() {
    let planned = "- [ ] fix(net): rotate the token #high #v0.2.0 <!-- id:sc-2 -->";
    assert!(
        sheet::is_later(planned, Some((0, 1, 0))),
        "the fixture's row is planned"
    );
    let v = vault(
        "planned",
        "",
        &format!("- [ ] fix(ui): the menu flickers #high <!-- id:sc-1 -->\n{planned}\n"),
    );
    let edited = |pick: Pick, text: Option<&str>, details: &[String]| {
        retext(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            text,
            None,
            details,
            false,
            None,
            Lane::Human,
            &Writer::of(None, None, None, None, &[], false),
        )
        .unwrap()
    };
    assert_eq!(
        edited(
            Pick::new(planned, true).unwrap(),
            Some("fix(net): rotate the host token"),
            &[]
        ),
        0
    );
    let row = "- [ ] fix(net): rotate the host token #high #v0.2.0 <!-- id:sc-2 -->";
    assert!(v.read().contains(row), "{}", v.read());
    assert_eq!(
        edited(
            Pick::new("host token", false).unwrap(),
            None,
            &["out of git".into()]
        ),
        0
    );
    assert!(
        v.read().contains(&format!("{row}\n  out of git\n")),
        "{}",
        v.read()
    );
    assert_eq!(
        drop(
            &v.p,
            &v.log,
            "scratch",
            &Pick::Id("sc-2".into()),
            Some("moot"),
            None,
            Lane::Human,
            None,
        )
        .unwrap(),
        0
    );
    let sheet = v.read();
    let closed = sheet.lines().find(|l| l.contains("id:sc-2")).unwrap();
    assert!(
        closed.starts_with("- [x] fix(net): rotate the host token"),
        "{sheet}"
    );
    assert!(
        closed.contains("#v0.2.0") && closed.contains("dropped: moot"),
        "{sheet}"
    );
    assert!(
        sheet.contains("- [ ] fix(ui): the menu flickers"),
        "{sheet}"
    );
}

// A `#p1` survived on a sheet (2026-11-21): no edit writes a priority word no reader knows.
// A row that already carries one still takes an edit, so it can be fixed or closed.
#[test]
fn an_edit_refuses_a_retired_priority_word() {
    let v = vault(
            "retired",
            "",
            "- [ ] fix(a): clean row #low <!-- id:sc-1 -->\n- [ ] fix(a): old row #p1 <!-- id:sc-2 -->\n",
        );
    let w = Writer::human();
    let id = |i: &str| Pick::Id(i.to_string());
    let tag_as = |pick: &Pick, t: &str| {
        tag(
            &v.p,
            &v.log,
            "scratch",
            pick,
            &[t.to_string()],
            &[],
            Lane::Human,
            &w,
        )
    };
    let before = v.read();
    let e = tag_as(&id("sc-1"), "p1").expect_err("refused").to_string();
    assert!(e.contains("#p1 is not a priority"), "{e}");
    let e = retext(
        &v.p,
        &v.log,
        "scratch",
        &id("sc-1"),
        Some("fix(a): clean row #medium"),
        None,
        &[],
        false,
        None,
        Lane::Human,
        &w,
    )
    .expect_err("refused")
    .to_string();
    assert!(e.contains("#medium is not a priority"), "{e}");
    let e = tag_as(&id("sc-2"), "p2").expect_err("refused").to_string();
    assert!(e.contains("#p2 is not a priority"), "{e}");
    // With a systems list the refusal comes before the standing epic is filed: a missing
    // systems binary would fail later, so this error proves nothing reached it.
    let e = retext(
        &v.p,
        &v.log,
        "scratch",
        &id("sc-1"),
        Some("fix(a): clean row #p3"),
        None,
        &[],
        false,
        Some("/nonexistent/systems"),
        Lane::Human,
        &w,
    )
    .expect_err("refused")
    .to_string();
    assert!(e.contains("#p3 is not a priority"), "{e}");
    assert_eq!(v.read(), before, "a refusal writes nothing");
    // NEGATIVE CONTROL: the row that already had #p1 still takes a tag.
    assert_eq!(tag_as(&id("sc-2"), "size/s").unwrap(), 0);
    assert!(v.read().contains("#size/s"));
    // #normal is a priority again (ar-4884): an edit writing it is accepted, and it
    // replaces the row's #low rather than joining it.
    assert_eq!(tag_as(&id("sc-1"), "normal").unwrap(), 0);
    let after = v.read();
    let row = after.lines().find(|l| l.contains("id:sc-1")).unwrap();
    assert!(row.contains("#normal") && !row.contains("#low"), "{row}");
}

// Filing skipped the check every edit ran, so a retired tag came back with the next new row (ar-12173).
#[test]
fn a_new_row_and_an_edit_refuse_a_retired_tag() {
    let row = "- [ ] fix(a): clean row #low <!-- id:sc-1 -->\n";
    let v = vault("retired-tag", "", row);
    let (w, before) = (Writer::human(), v.read());
    let file = |text: &str| {
        add(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            Lane::Human,
            &w,
        )
    };
    for tag in ["worker/fleet", "worker/requested"] {
        let e = file(&format!("fix(b): new row #{tag}")).expect_err("refused");
        let e = e.to_string();
        assert!(e.contains(&format!("#{tag} is retired")), "{e}");
    }
    let pick = Pick::Id("sc-1".into());
    let add_tag = ["worker/fleet".to_string()];
    let e = tag(
        &v.p,
        &v.log,
        "scratch",
        &pick,
        &add_tag,
        &[],
        Lane::Human,
        &w,
    );
    let e = e.expect_err("refused").to_string();
    assert!(e.contains("#worker/fleet is retired"), "{e}");
    assert_eq!(v.read(), before, "a refusal writes nothing");
    // NEGATIVE CONTROL: the word in backticks is no tag, and the row is filed.
    file("fix(b): drop `#worker/fleet` from the docs").unwrap();
    assert!(v.read().contains("drop `#worker/fleet`"));
}

#[test]
fn a_raw_add_waits_in_the_inbox_and_a_typed_one_goes_to_tasks() {
    let v = vault("add", "", "");
    add(
        &v.p,
        &v.log,
        "scratch",
        "the gun sound is off",
        &[],
        None,
        None,
        Lane::Human,
        &Writer::human(),
    )
    .unwrap();
    add(
        &v.p,
        &v.log,
        "scratch",
        "fix(audio): gun sound",
        &[],
        None,
        None,
        Lane::Human,
        &Writer::human(),
    )
    .unwrap();
    let s = v.read();
    let inbox = s.split("## Tasks").next().unwrap();
    assert!(inbox.contains("- [ ] the gun sound is off\n"), "{s}");
    let tasks = s.split("## Tasks").nth(1).unwrap();
    assert!(tasks.contains("fix(audio): gun sound"), "{s}");
    assert!(!tasks.contains("the gun sound is off"), "{s}");
    assert!(
        inbox_flag(&v.p).is_file(),
        "the inbox write wakes the triager"
    );
}

#[test]
fn the_parent_script_is_its_own_path_or_an_interpreters_first_word() {
    let argv = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
    let of = |s: &str| parent_script(&argv(s)).map(str::to_string);
    assert_eq!(
        of("/home/u/.local/bin/agent-ask post x").as_deref(),
        Some("agent-ask")
    );
    assert_eq!(
        of("bash /home/u/.local/bin/agent-queue add").as_deref(),
        Some("agent-queue")
    );
    assert_eq!(
        of("/usr/bin/python3.12 -I /x/research-pick").as_deref(),
        Some("research-pick")
    );
    assert_eq!(of("-zsh").as_deref(), None);
    // A string run by -c names no script, whatever words it holds.
    assert_eq!(of("/bin/zsh -c notes /x/agent-ask").as_deref(), None);
    assert_eq!(of("bash -c /x/agent-ask").as_deref(), None);
    assert_eq!(of("bash -lc /x/agent-ask").as_deref(), None);
    assert_eq!(of("perl -e /x/agent-ask").as_deref(), None);
    // A flag that takes a value does not name the script.
    assert_eq!(
        of("bash -o pipefail /x/agent-ask").as_deref(),
        Some("agent-ask")
    );
    assert_eq!(of("sh -e /x/agent-ask").as_deref(), Some("agent-ask"));
    assert_eq!(parent_script(&[]), None);
}

#[test]
fn an_origin_counts_only_from_the_runner_or_the_script_it_names() {
    let s = |v: &str| Some(v.to_string());
    let argv = |a: &str| a.split(' ').map(str::to_string).collect::<Vec<_>>();
    // A queue item `q`, a session `c`, a runner name: the environment's three words.
    let w = |q: Option<String>, run, o, parent: &str, plan| {
        Writer::of(q, s("c1"), run, o, &argv(parent), plan)
    };
    let zsh = "/bin/zsh -c notes";
    // A queue item's claim alone is named for the outbox note.
    let claimed = w(s("q1"), None, Some("agent-ask"), zsh, false);
    assert!(claimed.inboxes());
    assert_eq!(claimed.refused.as_deref(), Some("agent-ask"));
    // The named script vouches for the name, which labels the row but files nothing: a queue
    // item's row still waits for ingest.
    let vouched = w(s("q1"), None, Some("agent-ask"), "bash /b/agent-ask", false);
    assert_eq!(vouched.name.as_deref(), Some("agent-ask"));
    assert!(vouched.inboxes());
    // A runner's own name, and an --origin that equals it, name it; its row waits all the same.
    let runner = |run, o| Writer::of(None, None, run, o, &argv(zsh), false);
    assert_eq!(
        runner(s("ask-sweep"), None).name.as_deref(),
        Some("ask-sweep")
    );
    let own = runner(s("ask-sweep"), Some("ask-sweep"));
    assert!(own.inboxes() && own.refused.is_none());
    // NEGATIVE CONTROL: a runner name a session inherited names nothing.
    let inherited = w(None, s("ask-sweep"), Some("ask-sweep"), zsh, false);
    assert!(inherited.inboxes() && inherited.name.is_none());
    // `plan` is agent-queue filing a plan's row, and nothing else.
    assert_eq!(
        w(s("q1"), None, Some("plan"), "bash /b/agent-queue", true)
            .name
            .as_deref(),
        Some("plan")
    );
    assert!(w(s("q1"), None, Some("plan"), "bash /b/agent-queue", false)
        .name
        .is_none());
    assert!(w(s("q1"), None, Some("plan"), "bash /b/agent-ask", true)
        .name
        .is_none());
    assert!(w(s("q1"), None, Some("plan"), zsh, true).name.is_none());
}

#[test]
fn the_humans_own_session_takes_the_one_path_whatever_it_runs_and_a_person_files_now() {
    let argv = |a: &str| a.split(' ').map(str::to_string).collect::<Vec<_>>();
    let w =
        |o, parent: &str, plan| Writer::of(None, Some("c1".into()), None, o, &argv(parent), plan);
    let zsh = "/bin/zsh -c notes";
    // The human's own session (no queue item or runner) waits for intake whatever --origin it
    // types or tool it runs (ar-7422): an unvouched `plan` is refused, a vouched story row is
    // named, and both wait.
    let typed = w(Some("plan"), zsh, true);
    assert!(typed.inboxes() && typed.refused.as_deref() == Some("plan"));
    let story = w(Some("agent-queue"), "bash /b/agent-queue", false);
    assert!(story.inboxes() && story.carried());
    assert!(w(Some("agent-ask"), "bash /b/agent-ask", false).inboxes());
    // NEGATIVE CONTROL: a person's terminal is no automated writer, whatever it passes.
    let person = |o| Writer::of(None, None, None, o, &argv(zsh), false);
    assert!(!person(Some("anything")).inboxes() && !person(Some("anything")).held_to_grammar());
    assert!(person(None).person);
}

#[test]
fn the_pause_holds_every_writer_of_new_work_and_passes_work_already_on_the_board() {
    let run = |name: &str| Writer::of(None, None, Some(name.to_string()), None, &[], false);
    assert!(
        !Writer::of(None, None, None, None, &[], false).held_by_pause(),
        "a person"
    );
    // NEGATIVE CONTROLS: the intake runners, another runner and a hand session file new work, so
    // a paused board holds them.
    assert!(run("inbox-triage").held_by_pause());
    assert!(run("fleet-bench").held_by_pause());
    assert!(Writer::of(None, Some("c1".into()), None, None, &[], false).held_by_pause());
    let parent = ["bash".to_string(), "/x/agent-queue".to_string()];
    let plan = Writer::of(
        None,
        Some("c1".into()),
        None,
        Some(ORIGIN_PLAN),
        &parent,
        true,
    );
    assert_eq!(plan.name.as_deref(), Some(ORIGIN_PLAN));
    assert!(
        !plan.held_by_pause(),
        "a plan's phase is work already on the board"
    );
    // agent-land's record row of a PR it merged is no new work: the pause, the evidence gate and
    // the outbox pass it (ar-10649). NEGATIVE CONTROL: the same origin from another script is
    // unvouched, so it is any session's row.
    let land = |script: &str| {
        let parent = ["bash".to_string(), format!("/x/{script}")];
        Writer::of(
            None,
            Some("c1".into()),
            None,
            Some(ORIGIN_LANDED),
            &parent,
            false,
        )
    };
    let landed = land("agent-land");
    assert!(landed.landed_row() && !landed.held_by_pause() && !landed.inboxes_row("x", &[]));
    assert!(!landed.triage(Triage::Off).gated());
    let forged = land("other");
    assert!(!forged.landed_row() && forged.held_by_pause() && forged.inboxes_row("x", &[]));
}

#[test]
fn a_frozen_window_takes_an_add_next_time_unless_the_row_says_interrupt() {
    let v = vault(
        "window",
        "",
        "- [ ] fix(a): committed row #urgent <!-- id:sc-1 -->\n",
    );
    let dir = v.root.join("projects/scratch");
    let sheet = dir.join("README.md");
    let s = fs::read_to_string(&sheet).unwrap();
    fs::write(
        &sheet,
        s.replace(
            "Version: v0.1.0",
            "Version: v0.1.0 #prio/focus\nFocus until: 2099-01-01 00:00 +0000",
        ),
    )
    .unwrap();
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let ix = crate::epics::Index::of(&dir, Some((0, 1, 0)));
    let n = crate::window::record(&dir, "scratch", (0, 1, 0), day, None, &ix).unwrap();
    assert_eq!(n, Some(1));
    // An intake runner: the automated writer whose row is filed, not inboxed.
    let session = Writer {
        automated: true,
        ingest: true,
        runner: true,
        name: Some("inbox-plan".into()),
        ..Writer::human()
    };
    // `from_env` with no session, runner or --origin: a person at a terminal.
    let person = Writer {
        person: true,
        ..Writer::human()
    };
    let add_as = |text: &str, want: Option<&str>, w: &Writer| {
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            want,
            Lane::Human,
            w,
            None,
        )
        .unwrap()
    };
    assert_eq!(add_as("fix(b): mid-window add", None, &session), 0);
    assert_eq!(add_as("fix(c): the human's ask", None, &person), 0);
    assert_eq!(add_as("fix(g): play build 12", None, &Writer::human()), 0);
    assert_eq!(add_as("fix(d): a red #interrupt", None, &session), 0);
    assert_eq!(add_as("fix(e): voice ask", Some("voice"), &session), 0);
    assert_eq!(add_as("fix(f): a follow-up", Some("outbox"), &session), 0);
    assert_eq!(
        add_as("fix(h): voice red #interrupt", Some("voice"), &session),
        0
    );
    let s = v.read();
    let tags = |head: &str| {
        let row = s
            .lines()
            .find(|l| l.contains(head))
            .unwrap_or_else(|| panic!("{s}"));
        (row.contains("#interrupt"), row.contains("#v0.1.1"))
    };
    // Only the row says it is an interrupt: who files it does not (ar-3940). An agent add, an
    // outbox follow-up, a test writer (`Writer::human`), the human at a
    // terminal and a voice want all wait for the next window.
    assert_eq!(tags("fix(b): mid-window add"), (false, true), "{s}");
    assert_eq!(tags("fix(f): a follow-up"), (false, true), "{s}");
    assert_eq!(tags("fix(g): play build 12"), (false, true), "{s}");
    assert_eq!(tags("fix(c): the human's ask"), (false, true), "{s}");
    assert_eq!(tags("fix(e): voice ask"), (false, true), "{s}");
    // NEGATIVE CONTROL: a row that says it (#interrupt) goes in, whoever files it.
    assert_eq!(tags("fix(d): a red"), (true, false), "{s}");
    assert_eq!(tags("fix(h): voice red"), (true, false), "{s}");
    assert_eq!(tags("fix(a): committed row"), (false, false), "{s}");
}

#[test]
fn only_a_person_moves_reprioritizes_or_relocks_an_open_sprints_rows() {
    let v = vault(
        "frozen",
        "",
        "- [ ] fix(a): committed row #urgent <!-- id:sc-1 -->\n\
             - [ ] fix(b): uncommitted row <!-- id:sc-2 -->\n",
    );
    let dir = v.root.join("projects/scratch");
    let s = fs::read_to_string(v.sheet()).unwrap();
    fs::write(
        v.sheet(),
        s.replace(
            "Version: v0.1.0",
            "Version: v0.1.0 #prio/focus\nFocus until: 2099-01-01 00:00 +0000",
        ),
    )
    .unwrap();
    let (open, next) = ((0, 1, 0), (0, 1, 1));
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
    let ix = crate::epics::Index::of(&dir, Some(open));
    assert_eq!(
        crate::window::record(&dir, "scratch", open, day, None, &ix).unwrap(),
        Some(1)
    );
    let argv = vec!["/bin/zsh".to_string()];
    let s = |v: &str| Some(v.to_string());
    let item = Writer::of(s("q1"), None, None, None, &argv, false);
    let session = Writer::of(None, s("c1"), None, None, &argv, false);
    let person = Writer::of(None, None, None, None, &argv, false);
    let id = |i: &str| Pick::Id(i.to_string());
    let held = id("sc-1");
    let before = v.read();
    let refused = |r: Result<i32>| {
        let e = r.expect_err("refused").to_string();
        assert!(
            e.contains("open v0.1.0 sprint") && e.contains("terminal"),
            "{e}"
        );
    };
    let mv = |pick: &Pick, w: &Writer| {
        move_task(&v.p, &v.log, "scratch", pick, "v0.1.1", Lane::Human, w)
    };
    refused(mv(&held, &item));
    refused(mv(&held, &session));
    refused(step(&v.p, &v.log, "scratch", &held, 1, Lane::Human, &item));
    let urgent = ["urgent".to_string()];
    let high = ["high".to_string()];
    refused(tag(
        &v.p,
        &v.log,
        "scratch",
        &held,
        &high,
        &urgent,
        Lane::Human,
        &session,
    ));
    refused(tag(
        &v.p,
        &v.log,
        "scratch",
        &held,
        &[],
        &urgent,
        Lane::Human,
        &item,
    ));
    let words = |t: &str, w: &Writer| {
        let t = Some(t);
        retext(
            &v.p,
            &v.log,
            "scratch",
            &held,
            t,
            None,
            &[],
            false,
            None,
            Lane::Human,
            w,
        )
    };
    refused(words("fix(a): committed row #v0.1.1", &session));
    assert_eq!(v.read(), before, "a refusal writes nothing");
    // New words that keep the priority and the version aim are an edit like any other.
    assert_eq!(words("fix(a): the committed row", &item).unwrap(), 0);
    // A tag that leaves the priority alone, and a row the window does not hold, pass.
    let size = ["size/s".to_string()];
    assert_eq!(
        tag(
            &v.p,
            &v.log,
            "scratch",
            &held,
            &size,
            &[],
            Lane::Human,
            &item
        )
        .unwrap(),
        0
    );
    assert_eq!(mv(&id("sc-2"), &item).unwrap(), 0);
    // A relock replaces a snapshot, so only a person takes one; an empty version queues.
    assert!(crate::window::refuse_relock(&dir, open, &item).is_err());
    assert!(crate::window::refuse_relock(&dir, open, &session).is_err());
    assert!(crate::window::refuse_relock(&dir, open, &person).is_ok());
    assert!(crate::window::refuse_relock(&dir, next, &item).is_ok());
    // NEGATIVE CONTROL: the person moves the committed row.
    assert_eq!(mv(&held, &person).unwrap(), 0);
    let s = v.read();
    assert!(
        s.lines()
            .any(|l| l.contains("id:sc-1") && l.contains("#v0.1.1")),
        "{s}"
    );
}

// ar-3941 (2026-11-20): ucp-2743..2764 moved from the queued v0.5.5 to v0.5.6 kept their
// place in v0.5.5's snapshot. Only a person moves a queued sprint's committed row out of it.
#[test]
fn only_a_person_moves_a_row_out_of_a_queued_sprint() {
    let v = vault(
        "queued",
        "",
        "- [ ] fix(a): queued row #v0.1.1 <!-- id:sc-1 -->\n\
             - [ ] fix(b): uncommitted row #v0.1.1 <!-- id:sc-2 -->\n",
    );
    let dir = v.root.join("projects/scratch");
    fs::create_dir_all(dir.join("sprints")).unwrap();
    fs::write(
            crate::window::sprint_path(&dir, (0, 1, 1)),
            "# scratch v0.1.1 sprint\n\n## Committed\n<!-- window: opened=2026-11-20 due=2026-11-21 cut=2026-11-21T04:00 start=2026-11-20T04:00 -->\n- fix(a): queued row #v0.1.1 <!-- id:sc-1 -->\n<!-- /window -->\n",
        )
        .unwrap();
    assert!(crate::window::read(&dir, (0, 1, 1)).is_some());
    let argv = vec!["/bin/zsh".to_string()];
    let item = Writer::of(Some("q1".to_string()), None, None, None, &argv, false);
    let person = Writer::of(None, None, None, None, &argv, false);
    let id = |i: &str| Pick::Id(i.to_string());
    let held = id("sc-1");
    let before = v.read();
    let refused = |r: Result<i32>| {
        let e = r.expect_err("refused").to_string();
        assert!(
            e.contains("queued v0.1.1 sprint") && e.contains("relock"),
            "{e}"
        );
    };
    let mv = |pick: &Pick, to: &str, w: &Writer| {
        move_task(&v.p, &v.log, "scratch", pick, to, Lane::Human, w)
    };
    refused(mv(&held, "v0.1.2", &item));
    refused(mv(&held, "v0.1.0", &item));
    refused(step(&v.p, &v.log, "scratch", &held, 1, Lane::Human, &item));
    refused(step(&v.p, &v.log, "scratch", &held, -1, Lane::Human, &item));
    let words = retext(
        &v.p,
        &v.log,
        "scratch",
        &held,
        Some("fix(a): queued row #v0.1.2"),
        None,
        &[],
        false,
        None,
        Lane::Human,
        &item,
    );
    refused(words);
    let other = v.root.join("projects/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("summary.md"), "# other\n").unwrap();
    fs::write(
        other.join("README.md"),
        "# other\nVersion: v0.1.0\n\n## Tasks\n",
    )
    .unwrap();
    refused(move_to_project(
        &v.p,
        &v.log,
        "scratch",
        "other",
        &held,
        None,
        Lane::Human,
        &item,
        None,
    ));
    assert_eq!(v.read(), before, "a refusal writes nothing");
    // A row tagged for the queued version but not in its snapshot moves.
    assert_eq!(mv(&id("sc-2"), "v0.1.2", &item).unwrap(), 0);
    // NEGATIVE CONTROL: the person moves the committed row.
    assert_eq!(mv(&held, "v0.1.2", &person).unwrap(), 0);
    let s = v.read();
    assert!(
        s.lines()
            .any(|l| l.contains("id:sc-1") && l.contains("#v0.1.2")),
        "{s}"
    );
}

#[test]
fn filing_moves_the_line_to_a_typed_row_that_keeps_the_human_words() {
    let v = vault(
        "file",
        "- the gun sound is off\n  - since the top-down patch\n",
        "",
    );
    let pick = Pick::new("gun sound", false).unwrap();
    let rc = file(
        &v.p,
        &v.log,
        "scratch",
        &pick,
        &rows(&["fix(audio): gun sound #high"]),
    )
    .unwrap();
    assert_eq!(rc, 0);
    let s = v.read();
    let (inbox, tasks) = s.split_once("## Tasks").unwrap();
    assert!(
        !inbox.contains("gun sound"),
        "the line left the inbox:\n{s}"
    );
    let row = tasks
        .lines()
        .find(|l| l.contains("fix(audio): gun sound"))
        .unwrap();
    assert!(row.contains("#high"), "{row}");
    let today = chrono::Local::now().date_naive();
    assert_eq!(
        filed_on(row),
        Some(today.format("%Y-%m-%d").to_string()),
        "{row}"
    );
    assert!(
        tasks.contains("  was: the gun sound is off\n  - since the top-down patch\n"),
        "{s}"
    );
    let ev = crate::ingest::on_day(&v.p, &today.format("%Y-%m-%d").to_string());
    assert_eq!(ev.len(), 1, "one filing, one record");
    assert_eq!(
        (
            ev[0].action.as_str(),
            ev[0].to.as_str(),
            ev[0].lane.as_str(),
            ev[0].text.as_str()
        ),
        ("filed", "scratch", "human", "the gun sound is off")
    );
    // the line is gone, so a second run finds nothing to file
    assert_eq!(
        file(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            &rows(&["fix(audio): gun sound"])
        )
        .unwrap(),
        EXIT_NO_LINE
    );
}

/// The words of the lines left in `## Inbox`.
fn inbox_texts(s: &str) -> Vec<String> {
    sheet::inbox_lines(s).into_iter().map(|l| l.text).collect()
}

#[test]
fn a_dropped_inbox_line_leaves_is_recorded_with_its_why_and_restores() {
    let v = vault(
        "drop",
        "- a thought, not a task\n- keep this one\n",
        "- [ ] fix(ui): menu <!-- id:sc-4 -->\n",
    );
    let pick = Pick::new("a thought", false).unwrap();
    let drop = || inbox_drop(&v.p, &v.log, "scratch", &pick, "model: a note to self");
    assert_eq!(drop().unwrap(), 0);
    let s = v.read();
    assert_eq!(
        inbox_texts(&s),
        ["keep this one"],
        "only the named line leaves:\n{s}"
    );
    assert!(
        s.contains("## Dropped\n- a thought, not a task <!-- at:0 dropped: model: a note to self "),
        "{s}"
    );
    assert_eq!(
        s.matches("fix(ui): menu").count(),
        1,
        "no row was written:\n{s}"
    );
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let ev = crate::ingest::on_day(&v.p, &today);
    assert_eq!(ev.len(), 1, "one drop, one record");
    assert_eq!(
        (ev[0].action.as_str(), ev[0].why.as_deref()),
        ("dropped", Some("model: a note to self"))
    );
    // a line that is not there drops nothing (negative control)
    assert_eq!(drop().unwrap(), EXIT_NO_LINE);
    assert_eq!(inbox_restore(&v.p, &v.log, "scratch", &pick).unwrap(), 0);
    let s = v.read();
    assert_eq!(
        inbox_texts(&s),
        ["a thought, not a task", "keep this one"],
        "back at its place:\n{s}"
    );
    assert!(
        !s.contains("## Dropped"),
        "an emptied Dropped section goes:\n{s}"
    );
    let ev = crate::ingest::on_day(&v.p, &today);
    assert_eq!(ev.last().map(|e| e.action.as_str()), Some("restored"));
    assert_eq!(
        inbox_restore(&v.p, &v.log, "scratch", &pick).unwrap(),
        1,
        "nothing left to restore"
    );
}

#[test]
fn an_exact_drop_takes_the_line_by_its_raw_line_or_its_whole_words() {
    // two answered asks as `ptask inbox` prints them: their words, no `- [ ] `
    let asked = "chore(ask): Click Merge on PR 3718 (agents cannot merge a workflow permissions change); done? -> answered: merged (ask Oa4OaW) #size/s #agent";
    let sheet = "chore(ask): Decision sheet: file, drop or leave each older Inbox line below (213 lines, P3)? -> answered: recs (ask Av8bzF) #size/s #agent";
    let v = vault(
        "exact-drop",
        &format!(
            "- [ ] {sheet}\n- [ ] {asked}\n- [ ] fix(look): measure the cost #agent\n- [x] chore: ticked\n- [ ] chore: twin\n- chore: twin\n"
        ),
        "- [ ] fix(ui): menu <!-- id:sc-4 -->\n",
    );
    let run = |whole: &str| {
        inbox_drop(
            &v.p,
            &v.log,
            "scratch",
            &Pick::Exact(whole.into()),
            "answered",
        )
    };
    assert_eq!(run(sheet).unwrap(), 0, "by its words");
    assert_eq!(
        run(&format!("- [ ] {asked}")).unwrap(),
        0,
        "by its raw line"
    );
    let s = v.read();
    assert!(
        inbox_texts(&s).iter().all(|t| !t.contains("chore(ask)")),
        "both asks leave:\n{s}"
    );
    assert!(
        s.contains("- [ ] fix(look): measure the cost #agent"),
        "{s}"
    );
    // an edited line, part of one, or a ticked one matches nothing (negative control)
    for stale in [
        "fix(look): measure the cost",
        "- [ ] fix(look): measure the cost #agent #low",
        "chore: ticked",
    ] {
        assert_eq!(run(stale).unwrap(), EXIT_NO_LINE, "{stale}");
    }
    // words two lines share name neither, so nothing is written; the raw line names one
    let before = v.read();
    assert!(run("chore: twin").is_err());
    assert_eq!(v.read(), before);
    assert_eq!(run("- chore: twin").unwrap(), 0);
    let s = v.read();
    let left = inbox_texts(&s);
    assert!(
        left.iter().filter(|t| t.contains("chore: twin")).count() == 1
            && left
                .iter()
                .any(|t| t.contains("fix(look): measure the cost #agent"))
            && s.contains("- [x] chore: ticked"),
        "{s}"
    );
}

// ar-10069: a date-only `#at/2026-12-23` read as no gate, so dispatch started the row a week early.
// Every write path refuses an `#at/` in neither gate form, naming the hour form, and writes nothing.
fn names_the_hour_form(e: anyhow::Error) {
    let e = e.to_string();
    assert!(e.contains("#at/2026-12-31/HHMM"), "{e}");
    assert!(e.contains("#at/YYYY-MM-DD/HHMM"), "{e}");
}

const AT_ROW: &str = "- [ ] fix(a): clean row #low <!-- id:sc-1 -->\n";

fn tag_at(v: &Vault, add: &[&str], remove: &[&str]) -> Result<i32> {
    let s = |v: &[&str]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    let w = Writer::human();
    let one = Pick::Id("sc-1".into());
    tag(
        &v.p,
        &v.log,
        "scratch",
        &one,
        &s(add),
        &s(remove),
        Lane::Human,
        &w,
    )
}

fn edit_at(v: &Vault, text: Option<&str>, append: Option<&str>) -> Result<i32> {
    let (w, one) = (Writer::human(), Pick::Id("sc-1".into()));
    retext(
        &v.p,
        &v.log,
        "scratch",
        &one,
        text,
        append,
        &[],
        false,
        None,
        Lane::Human,
        &w,
    )
}

#[test]
fn a_new_row_with_an_at_gate_no_reader_holds_on_is_refused() {
    let v = vault("at-new", "", AT_ROW);
    let before = v.read();
    let text = "fix(a): wait a week #at/2026-12-31";
    let w = Writer::human();
    let added = intake::file(
        &v.p,
        &v.log,
        "scratch",
        text,
        &[],
        None,
        None,
        Lane::Human,
        &w,
        None,
    );
    names_the_hour_form(added.expect_err("add refused"));
    // `file --as` and every other new row pass through new_rows.
    let dir = v.root.join("projects/scratch");
    let texts = [text.to_string()];
    names_the_hour_form(
        new_rows(&v.p, "scratch", &dir, &texts, None, None, &[], &[]).expect_err("filed"),
    );
    assert_eq!(v.read(), before, "a refused write wrote nothing");
}

#[test]
fn tag_and_edit_refuse_an_at_gate_no_reader_holds_on() {
    let v = vault("at-edit", "", AT_ROW);
    let before = v.read();
    names_the_hour_form(tag_at(&v, &["at/2026-12-31"], &[]).expect_err("tag refused"));
    let text = Some("fix(a): clean row #at/2026-12-31");
    names_the_hour_form(edit_at(&v, text, None).expect_err("edit refused"));
    names_the_hour_form(edit_at(&v, None, Some("#at/2026-12-31")).expect_err("append refused"));
    assert_eq!(v.read(), before, "a refused write wrote nothing");
    // NEGATIVE CONTROL: both gate forms are written.
    assert_eq!(tag_at(&v, &["at/2026-12-31/0900"], &[]).unwrap(), 0);
    assert_eq!(edit_at(&v, None, Some("#at/0900")).unwrap(), 0);
    assert!(v.read().contains("#at/2026-12-31/0900"), "{}", v.read());
}

#[test]
fn a_row_filed_with_a_bad_at_gate_still_takes_an_edit_and_a_remove() {
    let v = vault(
        "at-old",
        "",
        "- [ ] fix(a): old row #at/2026-12-31 <!-- id:sc-1 -->\n",
    );
    assert_eq!(edit_at(&v, None, Some("more words")).unwrap(), 0);
    assert_eq!(tag_at(&v, &[], &["at/2026-12-31"]).unwrap(), 0);
    assert!(!v.read().contains("#at/2026-12-31"), "{}", v.read());
}

// ucp-4844: a cause that is back starts now, so its row reopens without the `#at/` date set for the
// last trip. A plain reopen, which undoes a false close, keeps it, and `#after/` clears on its own event.
#[test]
fn a_reopen_that_drops_holds_loses_the_at_gate_a_plain_one_keeps() {
    let row = |n: u8| {
        format!("- [x] fix(ui): one #size/s #after/sc-9 #at/2999-12-25/0900 #owner/agent <!-- id:sc-{n} done:2026-12-20 pr:{n} -->\n  goal: g\n  check: c\n")
    };
    let v = vault("reopen-unheld", "", &(row(1) + &row(2)));
    let why = "red again";
    for id in ["sc-1", "sc-2"] {
        assert_eq!(
            reopen(&v.p, &v.log, "scratch", id, why, Lane::Human).unwrap(),
            0
        );
    }
    drop_holds(&v.p, &v.log, "scratch", "sc-1", why).unwrap();
    let sheet = v.read();
    let line = |id: &str| sheet.lines().find(|l| l.contains(id)).unwrap_or_default();
    assert!(line("id:sc-1 ").starts_with("- [ ]"), "{sheet}");
    assert!(!line("id:sc-1 ").contains("#at/"), "{sheet}");
    assert!(line("id:sc-1 ").contains("#after/sc-9"), "{sheet}");
    assert!(line("id:sc-2 ").contains("#at/2999-12-25/0900"), "{sheet}");
}

/// A line break ended the row early and left its `<!-- id: -->` on the next line, where no pick
/// finds it.
#[test]
fn an_edit_refuses_a_line_break_and_writes_nothing() {
    let v = vault("line-break", "", AT_ROW);
    let before = v.read();
    let refused = |r: Result<i32>| {
        let e = r.expect_err("refused").to_string();
        assert!(e.contains("line break"), "{e}");
        assert_eq!(v.read(), before, "a refused write wrote nothing");
    };
    for text in ["fix(a): one\ntwo", "fix(a): one\r\ntwo", "fix(a): one\rtwo"] {
        refused(edit_at(&v, Some(text), None));
        refused(edit_at(&v, None, Some(text)));
        // The detail is written before the row, so the refusal comes before both.
        refused(retext(
            &v.p,
            &v.log,
            "scratch",
            &Pick::Id("sc-1".into()),
            Some(text),
            None,
            &["goal: a".to_string()],
            false,
            None,
            Lane::Human,
            &Writer::human(),
        ));
    }
    // `file --as` builds its rows here; `add` and `split` have moved later lines to the details.
    let dir = v.root.join("projects/scratch");
    let texts = ["fix(a): one\ntwo".to_string()];
    let filed = new_rows(&v.p, "scratch", &dir, &texts, None, None, &[], &[]);
    refused(filed.map(|_| 0));
    // The guard every row edit runs refuses it as well, whatever verb built the line.
    assert!(refuse_row_edit("- [ ] fix(a): one", "- [ ] fix(a): one\ntwo").is_err());
    // NEGATIVE CONTROL: a break at the ends is trimmed, and the row keeps its id.
    assert_eq!(edit_at(&v, Some("fix(a): new words\n"), None).unwrap(), 0);
    let row = v.read();
    let row = row.lines().find(|l| l.contains("new words")).unwrap();
    assert!(row.contains("<!-- id:sc-1 -->"), "{row}");
}
