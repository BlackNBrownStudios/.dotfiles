//! The cap on `improvements.md` ([`super::evict`]), split out of `improve.rs` for its length.

use super::tests::project;
use super::*;

#[test]
fn the_101st_line_closes_the_oldest_line_but_a_human_want() {
    let (root, p, log) = project("cap");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    let want = "keep this one #want/human";
    // `notes improve` refuses a want (board_work), so the kept line is one written before it did.
    assert_eq!(save(&p, &log, "demo", None, "seed", None).unwrap(), 0);
    let seeded = fs::read_to_string(&f)
        .unwrap()
        .replace("- seed (", &format!("- {want} ("));
    fs::write(&f, seeded).unwrap();
    for n in 1..=CAP {
        assert_eq!(
            save(&p, &log, "demo", None, &format!("nicety {n}"), None).unwrap(),
            0
        );
    }
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
    assert!(got.contains(&format!("- {want} (")), "{got}");
    assert!(
        !got.contains("- nicety 1 (") && got.contains("- nicety 2 ("),
        "{got}"
    );
    assert!(got.contains(&format!("- nicety {CAP} (")), "{got}");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    let closed: Vec<&str> = rec
        .lines()
        .filter(|l| l.contains("\"action\":\"improvement-closed\""))
        .collect();
    assert_eq!(closed.len(), 1, "{rec}");
    assert!(
        closed[0].contains("\"why\":\"note:evicted at cap\"")
            && closed[0].contains("\"text\":\"nicety 1\""),
        "{}",
        closed[0]
    );
    let _ = fs::remove_dir_all(&root);
}

/// ar-12977: at the cap, an oldest line the gate calls board work goes to the outbox before it
/// leaves; the plain nicety after it is closed and goes nowhere.
#[test]
fn the_cap_sends_an_oldest_board_work_line_to_the_outbox_and_closes_a_nicety() {
    let (root, p, log) = project("cap-board");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    let broken = "the export crashes on an empty board";
    let plan = "run ~/.claude/plans/foo.md";
    let nicety = "a nicer empty state";
    let mut file = format!("# demo - improvements\n\n- {broken} (2026-12-01)\n- {plan} (2026-12-01)\n- {nicety} (2026-12-01)\n");
    for n in 1..=CAP - 3 {
        file.push_str(&format!("- nicety {n} (2026-12-02)\n"));
    }
    fs::write(&f, file).unwrap();
    for n in ["one", "two", "three"] {
        let text = format!("new nicety {n}");
        assert_eq!(save(&p, &log, "demo", None, &text, None).unwrap(), 0);
    }
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
    for gone in [broken, plan, nicety] {
        assert!(!got.contains(gone), "{gone}: {got}");
    }
    let outbox = crate::outbox::read(&p).unwrap();
    for work in [broken, plan] {
        let sent: Vec<&str> = outbox.lines().filter(|l| l.contains(work)).collect();
        assert_eq!(sent.len(), 1, "{work}: {outbox}");
        assert!(
            sent[0].starts_with("- [ ] #agent #p:demo #from/") && sent[0].ends_with(work),
            "{}",
            sent[0]
        );
    }
    assert!(!outbox.contains(nicety), "a nicety goes nowhere: {outbox}");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    let closed: Vec<&str> = rec
        .lines()
        .filter(|l| l.contains("\"action\":\"improvement-closed\""))
        .collect();
    assert_eq!(closed.len(), 3, "{rec}");
    assert!(
        closed[0].contains("note:to the outbox at cap") && closed[0].contains(broken),
        "{}",
        closed[0]
    );
    assert!(
        closed[1].contains("names a plan file") && closed[1].contains(plan),
        "{}",
        closed[1]
    );
    assert!(
        closed[2].contains("\"why\":\"note:evicted at cap\"") && closed[2].contains(nicety),
        "{}",
        closed[2]
    );
    let _ = fs::remove_dir_all(&root);
}

/// An `improvements.md` of `oldest`, then `filler` more lines, each with its date stamp.
fn file_of(oldest: &[&str], filler: usize) -> String {
    let mut file = String::from("# demo - improvements\n\n");
    for text in oldest {
        file.push_str(&format!("- {text} (2026-12-01)\n"));
    }
    for n in 1..=filler {
        file.push_str(&format!("- filler {n} (2026-12-02)\n"));
    }
    file
}

/// ar-12977, seen live: a file already several lines over the cap drains them all on its next
/// write (43 in one go), so every board-work line among them reaches the outbox, not one.
#[test]
fn a_file_over_the_cap_sends_every_board_work_line_it_drains_to_the_outbox() {
    let (root, p, log) = project("cap-over");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    let work = [
        "the api key is printed in the deploy output",
        "saving a note fails and loses data",
    ];
    let niceties = [
        "a nicer empty state",
        "tidy the help text wording",
        "a softer border",
        "a wider sidebar",
    ];
    let oldest = [
        work[0],
        niceties[0],
        work[1],
        niceties[1],
        niceties[2],
        niceties[3],
    ];
    // CAP - 1 lines on top: the file holds CAP + 5 before the write and CAP + 6 after it.
    fs::write(&f, file_of(&oldest, CAP - 1)).unwrap();
    assert_eq!(
        save(&p, &log, "demo", None, "one more nicety", None).unwrap(),
        0
    );
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
    assert!(oldest.iter().all(|t| !got.contains(t)), "{got}");
    assert!(
        got.contains("- filler 1 (") && got.contains("- one more nicety ("),
        "{got}"
    );
    let outbox = crate::outbox::read(&p).unwrap();
    for w in work {
        let sent: Vec<&str> = outbox.lines().filter(|l| l.contains(w)).collect();
        let from = "- [ ] #agent #p:demo #from/";
        assert!(
            matches!(sent[..], [l] if l.starts_with(from)),
            "{w}: {outbox}"
        );
    }
    assert!(
        niceties.iter().all(|n| !outbox.contains(n)),
        "a nicety goes nowhere: {outbox}"
    );
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    let closed = |why: &str| {
        rec.lines()
            .filter(|l| l.contains("\"action\":\"improvement-closed\"") && l.contains(why))
            .count()
    };
    let (sent, evicted) = (closed("note:to the outbox at cap"), closed(EVICTED));
    assert_eq!((sent, evicted), (work.len(), niceties.len()), "{rec}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_new_line_past_a_full_file_of_human_wants_is_kept() {
    let (root, p, log) = project("cap-wants");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    for n in 1..=CAP {
        assert_eq!(
            save(&p, &log, "demo", None, &format!("want {n}"), None).unwrap(),
            0
        );
    }
    // Lines kept before `notes improve` refused a want (board_work): it writes none today.
    let mut have = fs::read_to_string(&f).unwrap();
    for n in 1..=CAP {
        have = have.replace(
            &format!("- want {n} ("),
            &format!("- want {n} #want/human ("),
        );
    }
    fs::write(&f, have).unwrap();
    assert_eq!(save(&p, &log, "demo", None, "a nicety", None).unwrap(), 0);
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP + 1);
    assert!(got.contains("- a nicety ("), "{got}");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    assert!(!rec.contains("improvement-closed"), "{rec}");
    let _ = fs::remove_dir_all(&root);
}

/// A tag only notes writes never rides from an old line into the outbox, where triage would take
/// it for a vouched writer's; a person's want on any channel stays in the file.
#[test]
fn the_cap_files_a_line_without_its_carried_tags_and_keeps_every_human_want() {
    let (root, p, log) = project("cap-tags");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    let want = "a darker theme #want/voice";
    let mut file = format!(
        "# demo - improvements\n\n- {want} (2026-12-01)\n- the export crashes on an empty board #want/outbox #origin/plan #p:other <!-- cause:x --> (2026-12-01)\n"
    );
    for n in 1..=CAP - 2 {
        file.push_str(&format!("- nicety {n} (2026-12-02)\n"));
    }
    fs::write(&f, file).unwrap();
    assert_eq!(save(&p, &log, "demo", None, "one more", None).unwrap(), 0);
    let got = fs::read_to_string(&f).unwrap();
    assert!(got.contains(want), "{got}");
    assert!(!got.contains("the export crashes"), "{got}");
    let outbox = crate::outbox::read(&p).unwrap();
    let sent: Vec<&str> = outbox
        .lines()
        .filter(|l| l.contains("the export crashes"))
        .collect();
    assert_eq!(sent.len(), 1, "{outbox}");
    assert!(
        sent[0].starts_with("- [ ] #agent #p:demo #from/")
            && sent[0].ends_with(" the export crashes on an empty board"),
        "{}",
        sent[0]
    );
    let _ = fs::remove_dir_all(&root);
}
