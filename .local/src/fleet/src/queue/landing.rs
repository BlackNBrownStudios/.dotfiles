//! When a queue item lands, with no guess from any session: how long its project's items took to
//! land over the 7 days before it was queued, the ones still open counted at their age then, as a
//! usual time (the median) and an 85% time. Items closed without landing are left out.
//!
//! Every night `fleet-bench landing score` scores the method on each project's items of the last 14
//! days, each against the estimate it would have had the moment it was queued, and appends one line
//! per project to `landing.jsonl` in the bench dir. A project shows an estimate only while its
//! newest score passes: at least [`MIN_SCORED`] items decided and between 75% and 95% of them
//! landed by their 85% time. Every other project reads "no estimate", never a wrong time. `agent-queue
//! list --json` gives each open item its `lands` field from the newest night ([`field`]) and the
//! hubs word it ([`word`]); plan
//! pasted-content-id-a97e-st-2-dev-null-compiled-glade, Approach 3.

use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The days of history one estimate reads.
// mechanism: the plan's method (Approach 3); the nightly score judges it, so a change is a design change
pub const WINDOW_S: i64 = 7 * 86_400;
/// The days of queued items one night's score covers.
// mechanism: the plan's method (Approach 3), the window the score is read over
pub const SCORE_S: i64 = 14 * 86_400;
/// Fewer decided items than this and the project shows no estimate.
// mechanism: the plan's method (Approach 3), the fewest items a share is read from
pub const MIN_SCORED: usize = 30;
/// The share landed by the 85% time a shown estimate keeps: outside it, the time is wrong.
pub const BAND: (f64, f64) = (0.75, 0.95);
/// The score history, one line per project per night.
pub const FILE: &str = "landing.jsonl";

/// What the method reads of one queue item.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub project: String,
    pub queued: i64,
    /// When it closed, None while it is open.
    pub finished: Option<i64>,
    pub landed: bool,
}

impl Item {
    /// One item of `agent-queue list --json`; None for one with no queued stamp.
    pub fn of(v: &Value) -> Option<Item> {
        let queued = clock::iso_epoch(v.str_at("queued"))?;
        let done = v.str_at("state") == "done";
        Some(Item {
            project: v.str_at("project").to_string(),
            queued,
            finished: clock::iso_epoch(v.str_at("finished")).filter(|_| done),
            landed: done && v.str_at("outcome") == "landed",
        })
    }
}

/// One project's estimate: seconds from queued to landed, usually and at 85%.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Est {
    pub usual_s: i64,
    pub p85_s: i64,
    /// The items it was read from.
    pub n: usize,
}

/// The nearest-rank `p` quantile of `v`, sorted in place; `v` is not empty.
fn quantile(v: &mut [i64], p: f64) -> i64 {
    v.sort_unstable();
    let rank = (p * v.len() as f64).ceil() as usize;
    v[rank.clamp(1, v.len()) - 1]
}

/// The estimate for `project` as it stood at `at`: its items queued in the 7 days before, each
/// at its landing time, or its age at `at` while still open then; one that closed by `at` without
/// landing is left out. None with no such item.
pub fn estimate(items: &[Item], project: &str, at: i64) -> Option<Est> {
    let mut took: Vec<i64> = items
        .iter()
        .filter(|i| i.project == project && i.queued < at && i.queued >= at - WINDOW_S)
        .filter_map(|i| match i.finished.filter(|f| *f <= at) {
            Some(f) => i.landed.then_some(f - i.queued),
            None => Some(at - i.queued),
        })
        .collect();
    if took.is_empty() {
        return None;
    }
    Some(Est {
        n: took.len(),
        usual_s: quantile(&mut took, 0.5),
        p85_s: quantile(&mut took, 0.85),
    })
}

/// One night's score of one project.
#[derive(Clone, Debug, PartialEq)]
pub struct Score {
    pub t: i64,
    pub project: String,
    /// Items decided against their 85% time, and how many landed by it.
    pub n: usize,
    pub by_p85: usize,
    /// The same against the usual time.
    pub n_usual: usize,
    pub by_usual: usize,
    /// The estimate at `t`, the one the hubs apply until the next night.
    pub now: Option<Est>,
}

impl Score {
    /// Whether the hubs show this project's estimate.
    pub fn shown(&self) -> bool {
        let rate = self.by_p85 as f64 / self.n.max(1) as f64;
        self.now.is_some() && self.n >= MIN_SCORED && rate >= BAND.0 && rate <= BAND.1
    }

    pub fn to_json(&self) -> String {
        let num = |n: usize| Value::Num(n as f64);
        let est = |f: fn(&Est) -> i64| json::num_or_null(self.now.as_ref().map(|e| f(e) as f64));
        Value::obj(vec![
            ("t", Value::Num(self.t as f64)),
            ("project", json::text(&self.project)),
            ("n", num(self.n)),
            ("by_p85", num(self.by_p85)),
            ("n_usual", num(self.n_usual)),
            ("by_usual", num(self.by_usual)),
            ("usual_s", est(|e| e.usual_s)),
            ("p85_s", est(|e| e.p85_s)),
            ("sample", num(self.now.map_or(0, |e| e.n))),
            ("shown", Value::Bool(self.shown())),
        ])
        .to_json()
    }

    fn of(v: &Value) -> Option<Score> {
        let n = |k: &str| v.at(k).as_f64().map(|x| x as usize);
        let s = |k: &str| v.at(k).as_f64().map(|x| x as i64);
        Some(Score {
            t: s("t")?,
            project: v.at("project").as_str()?.to_string(),
            n: n("n")?,
            by_p85: n("by_p85")?,
            n_usual: n("n_usual")?,
            by_usual: n("by_usual")?,
            now: s("usual_s").zip(s("p85_s")).map(|(usual_s, p85_s)| Est {
                usual_s,
                p85_s,
                n: n("sample").unwrap_or(0),
            }),
        })
    }
}

/// Each project's score at `now` over its items queued in the 14 days before: an item is decided
/// against a time once it landed, or once that time passed with it still open; one closed without
/// landing, or with no estimate when it was queued, is left out.
pub fn score(items: &[Item], now: i64) -> Vec<Score> {
    let mut by: BTreeMap<&str, Score> = BTreeMap::new();
    for i in items {
        by.entry(&i.project).or_insert_with(|| Score {
            t: now,
            project: i.project.clone(),
            n: 0,
            by_p85: 0,
            n_usual: 0,
            by_usual: 0,
            now: estimate(items, &i.project, now),
        });
        let open_or_landed = i.landed || i.finished.is_none_or(|f| f > now);
        if i.queued < now - SCORE_S || i.queued >= now || !open_or_landed {
            continue;
        }
        let Some(e) = estimate(items, &i.project, i.queued) else {
            continue;
        };
        let s = by.get_mut(i.project.as_str()).expect("inserted above");
        let landed_at = i.finished.filter(|f| i.landed && *f <= now);
        for (bound, n, hit) in [
            (e.p85_s, &mut s.n, &mut s.by_p85),
            (e.usual_s, &mut s.n_usual, &mut s.by_usual),
        ] {
            let due = i.queued + bound;
            match landed_at {
                Some(f) => {
                    *n += 1;
                    *hit += usize::from(f <= due);
                }
                None if due <= now => *n += 1,
                None => {}
            }
        }
    }
    by.into_values().collect()
}

/// The tail of the history [`newest`] reads: one night is a line per project (about 200 bytes),
/// so this holds hundreds of projects while every `agent-queue list` reads a few kilobytes.
// mechanism: a read size, how much of the file one list reads
const TAIL_BYTES: u64 = 64 * 1024;

/// Each project's newest score in `dir`'s history, the lines of its last night; empty with no
/// history yet. It reads the file's tail only, and a line that does not parse (the cut one at the
/// tail's start) is skipped.
pub fn newest(dir: &Path) -> BTreeMap<String, Score> {
    use std::io::{Read, Seek, SeekFrom};
    let mut text = String::new();
    if let Ok(mut f) = std::fs::File::open(dir.join(FILE)) {
        let len = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)));
        let mut raw = Vec::new();
        let _ = f.read_to_end(&mut raw);
        text = String::from_utf8_lossy(&raw).into_owned();
    }
    let mut out: BTreeMap<String, Score> = BTreeMap::new();
    let mut last = i64::MIN;
    for s in text.lines().filter_map(|l| Score::of(&json::parse(l)?)) {
        if s.t > last {
            last = s.t;
            out.clear();
        }
        if s.t == last {
            out.insert(s.project.clone(), s);
        }
    }
    out
}

/// The `lands` field `agent-queue list --json` gives an open item of `project` queued at
/// `queued`: its 85% time as a UTC stamp, `no estimate` when its project's score does not pass,
/// and None before any night has scored (the feature is not live).
pub fn field(scores: &BTreeMap<String, Score>, project: &str, queued: i64) -> Option<String> {
    if scores.is_empty() {
        return None;
    }
    let est = scores
        .get(project)
        .filter(|s| s.shown())
        .and_then(|s| s.now);
    Some(est.map_or_else(
        || NO_ESTIMATE.to_string(),
        |e| clock::utc_z(queued + e.p85_s),
    ))
}

/// What a project whose score does not pass shows.
pub const NO_ESTIMATE: &str = "no estimate";

/// What a hub draws for an item's `lands` field at `now`: `lands ~14:20` today, `lands ~12-31
/// 14:20` later, `late` once its 85% time has passed, and any other value as it is.
pub fn word(field: &str, now: i64) -> String {
    let Some(at) = clock::iso_epoch(field) else {
        return field.to_string();
    };
    if at <= now {
        "late".into()
    } else if clock::local_day(at) == clock::local_day(now) {
        format!("lands ~{}", clock::local_clock(at))
    } else {
        format!("lands ~{}", clock::local_md_hm(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3600;
    const NOW: i64 = 1_800_000_000;

    fn item(queued: i64, took: Option<i64>, landed: bool) -> Item {
        Item {
            project: "p".into(),
            queued,
            finished: took.map(|t| queued + t),
            landed,
        }
    }

    #[test]
    fn the_estimate_reads_the_week_before_counts_open_ones_at_their_age_and_drops_unlanded() {
        let items = [
            item(NOW - 10 * H, Some(H), true),
            item(NOW - 9 * H, Some(2 * H), true),
            item(NOW - 8 * H, Some(3 * H), true),
            item(NOW - 7 * H, None, false),    // open: 7h old at NOW
            item(NOW - 6 * H, Some(H), false), // cancelled: left out
            item(NOW - 8 * 86_400, Some(H), true), // before the week
            item(NOW + H, Some(H), true),      // queued after: unknown at NOW
        ];
        let e = estimate(&items, "p", NOW).unwrap();
        assert_eq!(
            e,
            Est {
                usual_s: 2 * H,
                p85_s: 7 * H,
                n: 4
            }
        );
        assert_eq!(estimate(&items, "q", NOW), None);
    }

    #[test]
    fn an_item_closed_after_the_estimate_counts_as_open_then() {
        // Cancelled 5h after queued, but at NOW-3h (2h in) nobody knew: it counts at 2h.
        let items = [item(NOW - 5 * H, Some(5 * H), false)];
        assert_eq!(
            estimate(&items, "p", NOW - 3 * H).map(|e| e.p85_s),
            Some(2 * H)
        );
    }

    /// Two weeks of items that each land in one hour, one in ten in five: the 85% time is an
    /// hour and nine in ten land by it, inside the band.
    fn steady() -> Vec<Item> {
        (0..60)
            .map(|k| {
                let took = if k % 10 == 9 { 5 * H } else { H };
                item(NOW - 14 * 86_400 + k * 5 * H, Some(took), true)
            })
            .collect()
    }

    #[test]
    fn a_steady_project_scores_inside_the_band_and_shows_its_time() {
        let s = score(&steady(), NOW);
        assert_eq!(s.len(), 1);
        let s = &s[0];
        assert!(s.n >= MIN_SCORED, "{s:?}");
        assert!(s.shown(), "{s:?}");
        let scores = [("p".into(), s.clone())].into();
        let w = word(&field(&scores, "p", NOW - 1800).unwrap(), NOW);
        assert!(w.starts_with("lands ~"), "{w}");
        assert_eq!(
            word(&field(&scores, "p", NOW - 2 * H).unwrap(), NOW),
            "late"
        );
    }

    #[test]
    fn history_that_no_longer_fits_reads_no_estimate() {
        // The negative control: the week before the scored two took a day an item, and every
        // item since lands in an hour. The estimates still carry the slow week, so every item
        // lands long before its 85% time: above the band, the time no longer says anything.
        let mut items: Vec<Item> = (0..40)
            .map(|k| item(NOW - 21 * 86_400 + k * 4 * H, Some(24 * H), true))
            .collect();
        items.extend((0..40).map(|k| item(NOW - 14 * 86_400 + k * 8 * H, Some(H), true)));
        let s = score(&items, NOW);
        assert!(!s[0].shown(), "{:?}", s[0]);
        let scores = [("p".to_string(), s[0].clone())].into();
        assert_eq!(field(&scores, "p", NOW - H).as_deref(), Some(NO_ESTIMATE));
        assert_eq!(
            field(&scores, "other", NOW - H).as_deref(),
            Some(NO_ESTIMATE)
        );
        assert_eq!(word(NO_ESTIMATE, NOW), NO_ESTIMATE);
    }

    #[test]
    fn too_few_items_read_no_estimate_and_no_history_reads_nothing() {
        let few: Vec<Item> = steady().into_iter().take(20).collect();
        assert!(!score(&few, NOW)[0].shown());
        assert_eq!(field(&BTreeMap::new(), "p", NOW), None);
    }

    #[test]
    fn an_open_item_is_decided_only_once_its_time_passed() {
        let mut items = steady();
        items.push(item(NOW - 30 * 60, None, false)); // open, its hour not up
        items.push(item(NOW - 3 * H, None, false)); // open, past its hour: a miss
        let base = score(&steady(), NOW)[0].clone();
        let s = &score(&items, NOW)[0];
        assert_eq!((s.n, s.by_p85), (base.n + 1, base.by_p85));
    }

    #[test]
    fn newest_reads_the_last_night_and_round_trips_a_line() {
        let dir = std::env::temp_dir().join(format!("landing-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = score(&steady(), NOW).remove(0);
        let old = Score {
            t: NOW - 86_400,
            project: "gone".into(),
            ..s.clone()
        };
        let text = format!("{}\nnot json\n{}\n", old.to_json(), s.to_json());
        std::fs::write(dir.join(FILE), text).unwrap();
        let got = newest(&dir);
        assert_eq!(got.keys().collect::<Vec<_>>(), ["p"]);
        assert_eq!(got["p"], s);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(newest(&dir).is_empty());
    }

    #[test]
    fn an_item_reads_from_the_queue_list() {
        let v = json::parse(r#"{"project":"p","queued":"2026-12-18T04:47:43Z","state":"done","finished":"2026-12-18T05:47:43Z","outcome":"landed"}"#).unwrap();
        let i = Item::of(&v).unwrap();
        assert_eq!((i.finished.unwrap() - i.queued, i.landed), (H, true));
        let open = json::parse(
            r#"{"project":"p","queued":"2026-12-18T04:47:43Z","state":"running","finished":""}"#,
        )
        .unwrap();
        assert_eq!(Item::of(&open).unwrap().finished, None);
        assert_eq!(Item::of(&json::parse(r#"{"project":"p"}"#).unwrap()), None);
    }

    #[test]
    fn an_item_cancelled_at_this_very_moment_is_not_scored() {
        let mut items = steady();
        let before = score(&items, NOW)[0].n;
        items.push(item(NOW - 5 * H, Some(5 * H), false));
        assert_eq!(score(&items, NOW)[0].n, before);
    }
}
