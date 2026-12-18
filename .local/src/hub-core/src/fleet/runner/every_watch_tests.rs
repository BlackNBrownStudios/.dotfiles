//! `every_watch`: the list Alerts' Watches draws, paused and quarantined included (Settings'
//! Watches read it until 2026-12-18).

use super::*;

const NOW: i64 = 1_800_000_000;

/// A watches, state and quarantine tree under the system temp dir, removed on drop.
struct Tree(PathBuf);
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl Tree {
    fn new(tag: &str) -> Tree {
        let root = std::env::temp_dir().join(format!(
            "hub-core-every-watch-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["watches", "state", "quarantine"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        Tree(root)
    }
    fn put(&self, path: &str, body: &str) {
        std::fs::write(self.0.join(path), body).unwrap();
    }
    fn read(&self) -> Vec<Watch> {
        let d = |s: &str| self.0.join(s);
        every_watch(&d("watches"), &d("state"), &d("quarantine"), NOW).unwrap()
    }
}

#[test]
fn the_paused_come_last_keeping_the_state_they_froze_at() {
    let t = Tree::new("paused");
    t.put(
        "watches/b-live.yaml",
        "name: b-live\nseverity: high\nwhat: checks b\n",
    );
    t.put("state/b-live.state", "TRIP\n");
    t.put("watches/c-calm.yaml", "name: c-calm\n");
    t.put("state/c-calm.state", "OK\n");
    t.put(
        "watches/a-off.yaml.paused",
        "name: a-off\nseverity: low\nsystem: fleet\nwhat: checks a\n",
    );
    t.put("state/a-off.state", "TRIP\n");
    let w = t.read();
    let rows: Vec<(&str, &str, bool)> = w
        .iter()
        .map(|r| (r.watch.as_str(), r.state.as_str(), r.paused))
        .collect();
    assert_eq!(
        rows,
        [
            ("b-live", "TRIP", false),
            ("c-calm", "OK", false),
            ("a-off", "TRIP", true)
        ]
    );
    assert_eq!(w[2].system, "fleet");
    assert_eq!(w[2].what.full(), "checks a");
    assert_eq!(
        w[2].level,
        crate::vocab::Level::Neutral,
        "a paused watch is grey"
    );
    // Only a red, unpaused watch can be quarantined; the live reader lists no paused one.
    assert_eq!(
        w.iter().map(Watch::can_quarantine).collect::<Vec<_>>(),
        [true, false, false]
    );
    let d = |s: &str| t.0.join(s);
    assert_eq!(watches(&d("watches"), &d("state")).unwrap().len(), 2);
}

#[test]
fn a_quarantine_in_force_is_read_from_its_file_and_one_past_its_until_is_not() {
    let t = Tree::new("quarantine");
    for n in ["a-red", "b-old", "c-none", "d-bad", "e-ended"] {
        t.put(&format!("watches/{n}.yaml"), &format!("name: {n}\n"));
        t.put(&format!("state/{n}.state"), "TRIP\n");
    }
    t.put(
        "quarantine/a-red.quarantine",
        &format!("{} ar-9 {} waits on the vendor fix\n", NOW + 3600, NOW - 60),
    );
    t.put(
        "quarantine/b-old.quarantine",
        &format!("{} ar-9 {} was parked\n", NOW - 1, NOW - 90_000),
    );
    t.put("quarantine/d-bad.quarantine", "soon nobody\n");
    // an ended quarantine is an empty file, so a renewal elsewhere never meets a delete in the store
    t.put("quarantine/e-ended.quarantine", "");
    // the machine-local state dir is not where a quarantine lives: a copy left there is not read
    t.put(
        "state/c-none.quarantine",
        &format!("{} ar-9 {} a stale local copy\n", NOW + 3600, NOW - 60),
    );
    let w = t.read();
    let got: Vec<(&str, Option<&str>)> = w
        .iter()
        .map(|r| {
            (
                r.watch.as_str(),
                r.quarantine.as_ref().map(|q| q.owner.as_str()),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("a-red", Some("ar-9")),
            ("b-old", None),
            ("c-none", None),
            ("d-bad", None),
            ("e-ended", None)
        ]
    );
    assert_eq!(
        w[0].quarantine.as_ref().unwrap().why.full(),
        "waits on the vendor fix"
    );
}
