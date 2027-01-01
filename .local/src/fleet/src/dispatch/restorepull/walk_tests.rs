//! The restore walk of one machine against scripted programs: which panes come back, as what, and when a lost
//! record is consumed, kept or owed.

use super::*;
use fleet_base::test_util::{calls::Script, Scratch};

/// A machine with one lost `hub` record, whose panes resume in its own `tree`.
struct Machine {
    dir: Scratch,
}

/// What one walk came to: whether it finished, and the calls it made.
struct Walked {
    ok: bool,
    log: String,
}

impl Machine {
    fn new(name: &str, panes: &[(&str, &str)]) -> Machine {
        let m = Machine {
            dir: Scratch::new(name),
        };
        for d in ["dispatch/panes", "store/spin-down", "tree"] {
            fs::create_dir_all(m.dir.0.join(d)).unwrap();
        }
        let tree = m.tree();
        let panes: Vec<String> = panes
            .iter()
            .map(|(window, id)| pane(window, id, &tree))
            .collect();
        fs::write(m.lost(), record(&panes)).unwrap();
        m
    }

    fn tree(&self) -> PathBuf {
        self.dir.0.join("tree")
    }

    fn lost(&self) -> PathBuf {
        self.dir.0.join("dispatch/panes/hub.lost.json")
    }

    fn restored(&self) -> bool {
        !self.lost().exists() && self.lost().with_file_name("hub.restored.json").exists()
    }

    fn owed(&self) -> bool {
        self.lost().with_file_name(".restore-owed").exists()
    }

    /// A script whose dispatch and spin-down stores are this machine's.
    fn script(&self) -> Script {
        let s = Script::new();
        for (k, d) in [
            ("FLEET_DISPATCH_DIR", "dispatch"),
            ("AGENT_STORE_DIR", "store"),
        ] {
            s.env(k, &self.dir.0.join(d).to_string_lossy());
        }
        s
    }

    /// Walk the lost records. `given` scripts its answers first, so they win over the defaults (one under a
    /// default's own needle answers its first call alone): nothing runs already, no item lists a conversation, no
    /// hold stands and every start works.
    fn walk(&self, dry: bool, given: impl FnOnce(&Script)) -> Walked {
        let s = self.script();
        given(&s);
        s.on("agent-core live alive", 1, "", "")
            .on("agent-queue mine", 1, "", "")
            .on("agent-hold show restore", 1, "", "")
            .ok("tmx ensure hub", "")
            .ok("store start", "")
            .ok("agent-notify", "");
        let ok = restore_here(&mut Pass::default(), dry, "");
        let log = s.log().join("\n");
        Walked { ok, log }
    }
}

fn pane(window: &str, id: &str, cwd: &Path) -> String {
    let cwd = cwd.display();
    format!(r#"{{"session":"dotfiles","window":"{window}","cwd":"{cwd}","claude":"{id}"}}"#)
}

fn record(panes: &[String]) -> String {
    let panes = panes.join(",");
    format!(r#"{{"server":"hub","instance":"10 1000","at":"","panes":[{panes}]}}"#)
}

impl Walked {
    fn reopened(&self, id: &str) -> bool {
        let resume = format!("--resume {id}");
        let mut starts = self.log.lines().filter(|l| l.contains("store start"));
        starts.any(|l| l.contains(&resume))
    }
}

#[test]
fn only_the_newest_claude_of_a_running_claude_item_is_prompted() {
    let item = |state: &str, sessions: &str, more: &str| {
        format!(r#"{{"state":"{state}","sessions":"{sessions}"{more}}}"#)
    };
    let (prompt, bypass) = ("carry on with it-1", "bypassPermissions");
    let codex = item("running", "c1", r#","agent":"codex""#);
    // dispatch restarted this one after the death: its mode holds, and it is the newer Claude's
    let restarted = item("running", "c1 c2", r#","mode":"plan""#);
    let cases = [
        (item("running", "c1", ""), ["it-1", bypass, prompt]),
        (item("running", "c0 c1", ""), ["it-1", bypass, prompt]),
        (item("review", "c1", ""), ["it-1", bypass, ""]),
        (codex, ["it-1", bypass, ""]),
        (restarted, ["", "plan", ""]),
    ];
    for (shown, want) in cases {
        let s = Script::new();
        s.env("RESTORE_PROMPT", "carry on with %s")
            .ok("agent-queue mine --sid c1 --newest", "it-1\n")
            .ok("agent-queue show it-1 --json", &shown);
        let p = Plan::of("c1");
        assert_eq!([&*p.item, &*p.mode, &*p.prompt], want, "{shown}");
    }
    let s = Script::new();
    s.on("agent-queue mine", 1, "", "");
    let p = Plan::of("c1");
    assert_eq!([&*p.item, &*p.mode, &*p.prompt], ["", bypass, ""]);
}

#[test]
fn a_record_that_grew_during_its_walk_is_kept_for_a_rerun() {
    let m = Machine::new("walk-grew", &[("one", "c1")]);
    let (lost, tree) = (m.lost(), m.tree());
    let grown = record(&[pane("one", "c1", &tree), pane("two", "c2", &tree)]);
    let died = grown.clone();
    let w = m.walk(false, move |s| {
        s.effect("tmx ensure hub", move |_| fs::write(&lost, &died).unwrap());
    });
    assert!(!w.ok && w.reopened("c1") && !w.reopened("c2"));
    assert_eq!(fs::read_to_string(m.lost()).unwrap(), grown);
}

#[test]
fn a_walk_that_cannot_read_the_running_sessions_reopens_nothing_and_stays_owed() {
    let m = Machine::new("walk-unread", &[("one", "c1")]);
    let paged = || {
        let w = m.walk(false, |s| {
            s.env("FLEET_RESTORE_PAGE", "1")
                .on("agent-core live alive", 2, "", "");
        });
        assert!(!w.ok && !w.reopened("c1") && m.lost().exists() && m.owed());
        let page = w.log.lines().find(|l| l.starts_with("agent-notify"));
        page.unwrap().to_string()
    };
    // it is retried each minute, so its page keeps one key; no reopen failed, so that key is unspent
    let first = paged();
    assert!(first.contains("-d restore-unread:") && !first.contains("restore-failed:"));
    assert_eq!(first, paged());
    let w = m.walk(false, |_| {});
    assert!(w.ok && w.reopened("c1") && m.restored() && !m.owed());
}

#[test]
fn a_walk_whose_sessions_stop_reading_midway_keeps_the_record_and_its_retry() {
    let m = Machine::new("walk-midway", &[("one", "c1"), ("two", "c2")]);
    let w = m.walk(false, |s| {
        s.on("agent-core live alive c2", 2, "", "");
    });
    assert!(!w.ok && w.reopened("c1") && !w.reopened("c2"));
    assert!(m.lost().exists() && m.owed());
}

#[test]
fn a_gone_tree_is_put_back_before_its_resume_and_skipped_when_it_is_not() {
    let m = Machine::new("walk-gone", &[("one", "c1")]);
    let tree = m.tree();
    fs::remove_dir(&tree).unwrap();
    let dry = m.walk(true, |_| {});
    assert!(dry.ok && !dry.log.contains("wt revive"));
    let record = fs::read(m.lost()).unwrap();
    // wt answers ok and the folder is still not there
    let w = m.walk(false, |s| {
        s.ok("wt revive", "revived it\n");
    });
    assert!(w.ok && !w.reopened("c1"));
    fs::write(m.lost(), record).unwrap();
    let back = tree.clone();
    let w = m.walk(false, move |s| {
        s.effect("wt revive", move |_| fs::create_dir(&back).unwrap());
    });
    assert!(w.ok && w.reopened("c1"));
    let at = |call: &str| w.log.find(call).unwrap();
    assert!(at(&format!("wt revive {} --branch", tree.display())) < at("store start"));
}

#[test]
fn a_failed_reopen_keeps_the_record_and_pages_only_from_the_unit() {
    let m = Machine::new("walk-failed", &[("one", "c1")]);
    let by_hand = m.walk(false, |s| {
        s.on("store start", 1, "", "");
    });
    assert!(!by_hand.ok && m.lost().exists() && !by_hand.log.contains("agent-notify"));
    let in_unit = m.walk(false, |s| {
        s.env("FLEET_RESTORE_PAGE", "1")
            .on("store start", 1, "", "");
    });
    assert!(!in_unit.ok && m.lost().exists());
    let page = "agent-notify -p normal -t restore: a reopen failed on ";
    assert!(in_unit.log.contains(page) && in_unit.log.contains("-d restore-failed:"));
}

#[test]
fn a_dry_walk_only_reads() {
    let m = Machine::new("walk-dry", &[("one", "c1")]);
    let w = m.walk(true, |_| {});
    assert!(w.ok && m.lost().exists() && !m.owed());
    let reads = "agent-core live alive c1\nagent-queue mine --sid c1 --newest";
    assert_eq!(w.log, reads);
}

#[test]
fn a_handed_over_walk_takes_no_server_and_no_dry_run() {
    let rc = |words: &[&str]| restore_words(words).map_or_else(|rc| rc, |_| 0);
    assert_eq!(rc(&["--defer"]), 0);
    assert_eq!(rc(&["--server", "hub", "--dry-run"]), 0);
    assert_eq!(rc(&["--defer", "--server", "hub"]), 2);
    assert_eq!(rc(&["--defer", "--dry-run"]), 2);
}

#[test]
fn a_walk_sets_and_releases_only_its_own_restore_hold() {
    let m = Machine::new("walk-hold", &[]);
    fs::remove_file(m.lost()).unwrap();
    // the hold as `show` prints it, who still waits, and what the walk does to the hold
    let own = format!("by: {RESTORE_BY}\nroster: c1,c2\n");
    let cases = [
        ("", "c1", "set"),
        (own.as_str(), "c1,c2", ""),
        (own.as_str(), "c2", "set"),
        (own.as_str(), "", "release"),
        ("by: someone\n", "c1", ""),
        ("by: someone\n", "", ""),
    ];
    for (hold, waits, does) in cases {
        let s = m.script();
        let none = i32::from(hold.is_empty());
        s.on("agent-hold show restore", none, hold, "")
            .ok("agent-hold", "");
        let waiting = waits.split(',').filter(|w| !w.is_empty());
        let pass = Pass {
            restore_owed: waiting.map(str::to_string).collect(),
            ..Pass::default()
        };
        restore_pace(&pass, "");
        let did = ["set", "release"].map(|v| s.count(&format!("agent-hold {v} restore")) > 0);
        assert_eq!(
            did,
            [does == "set", does == "release"],
            "{hold:?} {waits:?}"
        );
        assert_eq!(m.owed(), !waits.is_empty(), "{hold:?} {waits:?}");
    }
}
