//! Which active items hold their file locks: the stuck markers reap writes (a red held for its
//! watch, a partial parked for its landing), the PRs a parked partial still waits on, and the asks an
//! item in review waits on. `locks::holders` asks this module of each active item.

use super::locks::{in_flight, merge_keys, partial_rest, words};
use super::sys;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::queue::asks::{self, item_asks};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The title line of the marker reap writes for a red item it holds for its watch (settle.sh
/// watch_wait), and for a partial parked for its final landing (settle.sh PARTIAL_LAND_TITLE).
const WATCH_TITLE: &str = "fix(red): ";
const LAND_TITLE: &str = "chore(land): ";

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Watch,
    Land,
}

/// The stuck markers reap wrote, by slug: which wait each names and when it was written.
pub(super) struct Marks(HashMap<String, (Mark, i64)>);

impl Marks {
    pub(super) fn load(dir: &Path) -> Marks {
        let files = std::fs::read_dir(dir.join("stuck")).into_iter().flatten();
        Marks(
            files
                .flatten()
                .filter_map(|e| {
                    let text = std::fs::read(e.path()).ok()?;
                    let text = String::from_utf8_lossy(&text);
                    let title = text.lines().nth(1)?;
                    let mark = if title.starts_with(WATCH_TITLE) {
                        Mark::Watch
                    } else if title.starts_with(LAND_TITLE) {
                        Mark::Land
                    } else {
                        return None;
                    };
                    let slug = e.file_name().to_string_lossy().into_owned();
                    Some((slug, (mark, std::fs::metadata(e.path()).ok()?.mtime())))
                })
                .collect(),
        )
    }

    /// A marker of this kind written since the item's `started:`, so a `--repeat` rerun's live
    /// session is not read by an old run's marker.
    fn on(&self, it: &Value, mark: Mark) -> bool {
        let slug = it.at("slug").as_str().unwrap_or_default();
        let started = it
            .at("started")
            .as_str()
            .and_then(|s| clock::from_utc_iso(s).ok())
            .unwrap_or(0);
        self.0
            .get(slug)
            .is_some_and(|(m, at)| *m == mark && *at >= started)
    }

    fn partial(it: &Value) -> bool {
        it.at("partial").text() == "yes"
    }

    /// A partial parked for its final landing: in review under its marker, or past
    /// DISPATCH_ORPHAN_HOURS queued on the ask reap posted, its marker gone (ar-9811).
    pub(super) fn parked_partial(&self, it: &Value) -> bool {
        Self::partial(it)
            && match it.at("state").as_str() {
                Some("review") => self.on(it, Mark::Land),
                Some("queued") => words(it, "tags")
                    .iter()
                    .any(|t| fleet_store::queue::gatetag::ask_id(t).is_some()),
                _ => false,
            }
    }

    /// Whether an active item holds its locks. A queued one holds only with work in flight (with
    /// none, hc-1865 kept hc-1864 off for 11h, ar-8361) and no hold: one parked on an ask, a time or
    /// another item holds nothing, and its landing rebases onto what merged meanwhile (ar-10103).
    /// Nor does a red item in review only for its watch to read OK, every PR of it merged (ar-3447
    /// and ar-4665 held agent-runtime/watch for days, ar-8064), nor a parked partial whose every PR
    /// landed (ucp-4319, ar-9022) or was `closed` unmerged: nothing of it is in flight, and its ask
    /// decides retry or close (ar-9835). Nor does an item in review while an ask it names is
    /// `pending` (`asked`): it waits on the human's OK, and one did so for 11 days and held three
    /// items off ansible/playbooks/site.yml (hc-2271, ar-12070). An answer makes it hold again until
    /// it merges. A merge's step keeps its merge locks, which order one project's applies.
    pub(super) fn holds(
        &self,
        it: &Value,
        closed: &HashSet<String>,
        asked: &HashSet<String>,
    ) -> bool {
        let state = it.at("state").as_str();
        if state == Some("queued") && !(in_flight(it) && *it.at("hold") == Value::Null) {
            return false;
        }
        let parked = state == Some("review") && merge_keys(it).is_none();
        if parked && item_asks(it).iter().any(|id| asked.contains(id)) {
            return false;
        }
        if self.parked_partial(it) {
            let named = !words(it, "pr").is_empty() || !words(it, "open_pr").is_empty();
            let settled = partial_rest(it)
                .iter()
                .all(|r| closed.contains(&r.to_ascii_lowercase()));
            return !(named && settled);
        }
        let prs = words(it, "pr").len();
        let landed = prs > 0 && words(it, "merged").len() >= prs;
        !(state == Some("review") && !Self::partial(it) && landed && self.on(it, Mark::Watch))
    }
}

/// Of the asks the review items name, those still `pending` in the ask store: one that cannot be
/// read is not, so its item keeps its locks.
pub(super) fn pending_asks(active: &[Value], root: &Path) -> HashSet<String> {
    let review = active
        .iter()
        .filter(|it| it.at("state").as_str() == Some("review"));
    review
        .flat_map(item_asks)
        .filter(|id| asks::read(root, id).is_some_and(|a| a.get("status") == "pending"))
        .collect()
}

/// The PRs the PR store reads closed unmerged, `owner/repo#n` lowercased. Exit 1 is a repo synced
/// over 30 minutes ago, the rest still printed: a PR it reads closed stays closed. Any other failure
/// reads none closed, so every rest keeps its hold (ar-9835).
pub(super) fn closed_prs() -> HashSet<String> {
    let r = sys::read(&["schedules-sync", "prs", "all", "--state", "closed"], None);
    let rows = if matches!(r.code, 0 | 1) {
        json::parse(r.out.trim())
    } else {
        None
    };
    rows.iter()
        .flat_map(|v| v.items())
        .map(|p| format!("{}#{}", p.at("repo").text(), p.at("number").text()).to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn a_marker_frees_only_the_run_it_was_written_for() {
        let at = clock::from_utc_iso("2026-12-01T00:00:00Z").unwrap();
        let marks = Marks(HashMap::from([
            ("w".to_string(), (Mark::Watch, at)),
            ("l".to_string(), (Mark::Land, at)),
        ]));
        let none = HashSet::new();
        let holds = |t: &str| marks.holds(&item(t), &none, &none);
        assert!(!holds(
            r#"{"slug":"w","state":"review","pr":"o/r#1","merged":"abc","started":"2026-11-30T00:00:00Z"}"#
        ));
        assert!(holds(
            r#"{"slug":"w","state":"review","pr":"o/r#1","merged":"abc","started":"2026-12-02T00:00:00Z"}"#
        ));
        assert!(holds(
            r#"{"slug":"w","state":"review","pr":"o/r#1 o/r#2","merged":"abc"}"#
        ));
        assert!(!holds(
            r#"{"slug":"l","state":"review","partial":"yes","pr":"o/r#1","landed_by":"x=o/r#1"}"#
        ));
        let open = r#"{"slug":"l","state":"review","partial":"yes","pr":"o/r#1"}"#;
        assert!(holds(open));
        assert!(!marks.holds(&item(open), &HashSet::from(["o/r#1".to_string()]), &none));
        // a queued item holds only with work in flight and no gate of its own
        assert!(holds(
            r#"{"slug":"q","state":"queued","pr":"o/r#1","hold":null}"#
        ));
        assert!(!holds(
            r#"{"slug":"q","state":"queued","pr":"o/r#1","hold":"after:x"}"#
        ));
        assert!(!holds(r#"{"slug":"q","state":"queued","hold":null}"#));
    }

    /// The slugs of `rows` (slug, fields) that hold, each marked `mark` at a fixed hour and started before.
    fn held(mark: Mark, rows: &[(&str, &str)], closed: &[&str]) -> Vec<String> {
        let at = clock::from_utc_iso("2026-12-01T00:00:00Z").unwrap();
        let marks = Marks(
            rows.iter()
                .map(|(s, _)| (s.to_string(), (mark, at)))
                .collect(),
        );
        let closed: HashSet<String> = closed.iter().map(|r| r.to_string()).collect();
        rows.iter()
            .filter(|(slug, f)| {
                let it = item(&format!(r#"{{"slug":"{slug}","state":"review",{f}}}"#));
                marks.holds(&it, &closed, &HashSet::new())
            })
            .map(|(slug, _)| slug.to_string())
            .collect()
    }

    #[test]
    fn a_red_in_review_for_its_watch_alone_frees_its_files_once_every_pr_merged() {
        let rows = [
            ("gone", r#""pr":"o/g#12 o/c#3","merged":"aaa bbb""#),
            ("half", r#""pr":"o/g#13 o/c#4","merged":"ccc""#),
            ("partial", r#""pr":"o/g#14","merged":"ddd","partial":"yes""#),
            ("nopr", r#""pr":"","merged":"""#),
        ];
        assert_eq!(held(Mark::Watch, &rows, &[]), ["half", "partial", "nopr"]);
        // the marker of another wait frees none of them (ar-8064)
        assert_eq!(held(Mark::Land, &rows[..1], &[]), ["gone"]);
    }

    #[test]
    fn a_parked_partial_frees_its_files_once_every_pr_landed_or_closed() {
        let rows = [
            // ucp-4319's shape: refs in another case, one landed PR still in open_pr (ar-9022)
            (
                "landed",
                r#""partial":"yes","pr":"o/c#3 o/g#12","open_pr":"o/g#12","landed_by":"s=O/C#3 s=o/g#12""#,
            ),
            (
                "rest",
                r#""partial":"yes","pr":"o/c#4 O/G#13","landed_by":"s=o/c#4""#,
            ),
            (
                "open",
                r#""partial":"yes","pr":"o/g#14","open_pr":"o/g#15","landed_by":"s=o/g#14""#,
            ),
            ("nopr", r#""partial":"yes","pr":"""#),
            ("whole", r#""pr":"o/g#20","landed_by":"s=o/g#20""#),
        ];
        assert_eq!(
            held(Mark::Land, &rows, &[]),
            ["rest", "open", "nopr", "whole"]
        );
        // a rest closed unmerged is settled too (ar-9835)
        assert_eq!(
            held(Mark::Land, &rows, &["o/g#13"]),
            ["open", "nopr", "whole"]
        );
        assert_eq!(held(Mark::Watch, &rows[..1], &[]), ["landed"]);
    }

    #[test]
    fn a_stuck_marker_is_read_by_its_title_line() {
        let dir = std::env::temp_dir().join(format!("holding-marks-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("stuck")).unwrap();
        for (slug, title) in [
            ("w", format!("{WATCH_TITLE} o/r#1")),
            ("l", format!("{LAND_TITLE} o/r#1")),
            (
                "other",
                "chore(review): reap has not read agent-ask".to_string(),
            ),
        ] {
            std::fs::write(dir.join("stuck").join(slug), format!("1 0\n{title}\n")).unwrap();
        }
        let marks = Marks::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let on = |slug: &str, m: Mark| marks.on(&item(&format!(r#"{{"slug":"{slug}"}}"#)), m);
        assert!(on("w", Mark::Watch) && !on("w", Mark::Land));
        assert!(on("l", Mark::Land) && !on("l", Mark::Watch));
        assert!(!on("other", Mark::Watch) && !on("other", Mark::Land));
        assert_eq!(marks.0.len(), 2);
    }

    #[test]
    fn an_item_in_review_on_a_pending_ask_holds_no_file_and_an_answered_one_does() {
        let root = std::env::temp_dir().join(format!("locks-asks-{}", std::process::id()));
        std::fs::create_dir_all(root.join("p")).unwrap();
        let ask = |id: &str, status: &str| {
            std::fs::write(
                root.join(format!("p/{id}.md")),
                format!("id: {id}\nstatus: {status}\n"),
            )
            .unwrap()
        };
        ask("Wait1", "pending");
        ask("Said1", "answered");
        // hc-2271 as it sat 11 days: green, waiting on the human's merge approval
        let active: Vec<Value> = [
            r#"{"slug":"merge","state":"review","pr":"o/r#1","merge_ask":"Wait1 1ef8992"}"#,
            r#"{"slug":"tag","state":"review","pr":"o/r#2","tags":"tier3 ask:Wait1"}"#,
            r#"{"slug":"said","state":"review","pr":"o/r#3","merge_ask":"Said1 1ef8992"}"#,
            r#"{"slug":"gone","state":"review","pr":"o/r#4","merge_ask":"Nope1 1ef8992"}"#,
            r#"{"slug":"run","state":"running","pr":"o/r#5","merge_ask":"Wait1 1ef8992"}"#,
            r#"{"slug":"after-merge-abc1234-7-r","state":"review","project":"p","ask":"Wait1"}"#,
        ]
        .iter()
        .map(|t| item(t))
        .collect();
        let asked = pending_asks(&active, &root);
        assert_eq!(asked, HashSet::from(["Wait1".to_string()]));
        let marks = Marks(HashMap::new());
        let none = HashSet::new();
        let holding: Vec<String> = active
            .iter()
            .filter(|it| marks.holds(it, &none, &asked))
            .map(|it| it.at("slug").text())
            .collect();
        // NEGATIVE CONTROLS: an answered ask, one the store has not, a running item and a merge's
        // step, whose lock orders the project's applies, still hold
        assert_eq!(holding, ["said", "gone", "run", "after-merge-abc1234-7-r"]);
        // a second item on the parked item's file dispatches; one on a holder's file waits
        let holders: Vec<(String, String)> = holding
            .iter()
            .map(|s| (s.clone(), format!("p:{s}/f.rs")))
            .collect();
        let queued: Vec<Value> = ["merge", "said"]
            .iter()
            .map(|s| {
                item(&format!(
                    r#"{{"slug":"q-{s}","project":"p","state":"queued","task":"edit {s}/f.rs"}}"#
                ))
            })
            .collect();
        let out = crate::dispatch::locks::split(&queued, &holders, &HashSet::new(), |_| None);
        let slugs =
            |v: &[Value]| -> Vec<String> { v.iter().map(|it| it.at("slug").text()).collect() };
        assert_eq!(slugs(&out.kept), ["q-merge"]);
        assert_eq!(slugs(&out.held), ["q-said"]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
