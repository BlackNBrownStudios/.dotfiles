//! The Sessions tab's watch log: `fleet-sessions`' transitions and the swimlanes built from them.

use std::path::Path;

use agent_core::seglog::{by_stamp, Log, WATCH_STAMP};
use serde::Serialize;
use serde_json::Value;

use super::{LANE_HOURS, WATCH_LOG_LINES};
use crate::session_actions::Runner;

/// One line of the log `~/.agent/shepherd/watch.log` (`agent_core::seglog`), written by `fleet-sessions` `transitions()`:
/// `YYYY-MM-DD HH:MM  <target>  new: <BUCKET> (<why>) sid=<id>`, `... <target>  gone sid=<id>`, or
/// `... <target>  <field> <old> -> <new>[, <field> <old> -> <new>...][ (<why>)]`, where the
/// reason is present only when the stage changed. Rows from before the id was logged end without
/// ` sid=<id>`. Times are the host's local time.
#[derive(Serialize, Debug, PartialEq)]
pub struct Transition {
    pub ts: String,
    pub target: String,
    /// `new`, `gone` or `change`.
    pub kind: &'static str,
    /// The bucket left, for a stage change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The bucket entered, for `new` and a stage change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Every field the line changed (`sync`, `ci`, `stage`, ...), for filtering.
    pub fields: Vec<String>,
    /// The session id a `new` or `gone` row ends in; absent on older rows. A target is reused
    /// within a day, so only this ties a close to the nudge before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    /// The row as fleet-state logged it, without the ` sid=<id>` suffix: the feed parses its
    /// cells, so it is sent as written.
    #[serde(rename = "text")]
    pub log_line: String,
}

pub fn parse_transition(line: &str) -> Option<Transition> {
    let mut parts = line.splitn(3, "  ");
    let ts = parts.next()?.trim();
    let target = parts.next()?.trim();
    let text = parts.next()?.trim();
    if ts.len() != WATCH_STAMP || target.is_empty() || text.is_empty() {
        return None;
    }
    // Only a new or gone row ends in the id; a change row's last cell is never read for one.
    let (text, sid) = match text.rsplit_once(" sid=") {
        Some((body, id))
            if !id.is_empty()
                && !id.contains(char::is_whitespace)
                && (body == "gone" || body.starts_with("new: ")) =>
        {
            (body, Some(id.to_string()))
        }
        _ => (text, None),
    };
    let mut t = Transition {
        ts: ts.into(),
        target: target.into(),
        kind: "change",
        from: None,
        to: None,
        fields: vec![],
        sid,
        log_line: text.into(),
    };
    if text == "gone" {
        t.kind = "gone";
    } else if let Some(rest) = text.strip_prefix("new: ") {
        t.kind = "new";
        t.to = rest.split_whitespace().next().map(String::from);
    } else {
        // The reason is the stage's, and comes last; the cells before it never hold " (".
        let cells = text.split(" (").next().unwrap_or(text);
        for cell in cells.split(", ") {
            let Some((field, change)) = cell.split_once(' ') else {
                continue;
            };
            t.fields.push(field.into());
            if field == "stage" {
                if let Some((a, b)) = change.split_once(" -> ") {
                    t.from = Some(a.into());
                    t.to = Some(b.into());
                }
            }
        }
    }
    Some(t)
}

#[derive(Serialize)]
pub struct Watch {
    /// `state.json` as `fleet-sessions --write` left it with live asks (`state`), or null.
    pub state: Value,
    /// Oldest first.
    pub transitions: Vec<Transition>,
    /// The last day's swimlanes, drawn as served.
    pub lanes: Lanes,
}

/// The last `WATCH_LOG_LINES` of watch.log over every machine, oldest first. Only each machine's end
/// is read: the log only grows (26 MB by 2026-12), and a line averages under 100 bytes, so a kilobyte
/// per line kept covers them with room.
pub fn transitions(log: &Log) -> Vec<Transition> {
    let log = log.tail(WATCH_LOG_LINES as u64 * 1024).unwrap_or_default();
    let lines = by_stamp(log.lines(), WATCH_STAMP);
    let skip = lines.len().saturating_sub(WATCH_LOG_LINES);
    lines[skip..]
        .iter()
        .filter_map(|l| parse_transition(l))
        .collect()
}

pub fn watch(state: &Path, log: &Log, r: &dyn Runner) -> Watch {
    let state = super::state(state, r);
    let transitions = self::transitions(log);
    let lanes = lanes(
        &state,
        &transitions,
        chrono::Utc::now().timestamp_millis(),
        &chrono::Local,
    );
    Watch {
        state,
        transitions,
        lanes,
    }
}

/// One bucket a session held, from `a` to `b` (epoch ms).
#[derive(Serialize, Debug, PartialEq)]
pub struct LaneSeg {
    pub a: i64,
    pub b: i64,
    pub key: String,
    /// `09:12-10:40`, in the host's clock.
    #[serde(rename = "span")]
    pub clock_range: String,
}

/// One session's last day: its buckets in order. A lane of a session that ended is `gone`.
#[derive(Serialize, Debug, PartialEq)]
pub struct Lane {
    pub target: String,
    pub gone: bool,
    pub segs: Vec<LaneSeg>,
}

/// The swimlanes over `t0..until` (epoch ms), live sessions first in bucket order.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Lanes {
    pub t0: i64,
    pub until: i64,
    pub lanes: Vec<Lane>,
}

struct Building {
    lane: Lane,
    cur: Option<String>,
    since: i64,
    gone_at: Option<i64>,
}

/// `ms` (epoch ms) as `HH:MM` in `tz`.
fn lane_clock<Tz: chrono::TimeZone>(tz: &Tz, ms: i64) -> String {
    use chrono::Timelike;
    tz.timestamp_millis_opt(ms)
        .single()
        .map(|d| format!("{:02}:{:02}", d.hour(), d.minute()))
        .unwrap_or_default()
}

/// A watch.log local time (`%Y-%m-%d %H:%M` in `tz`) as epoch ms.
fn lane_at<Tz: chrono::TimeZone>(tz: &Tz, ts: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(ts, "%Y-%m-%d %H:%M")
        .ok()
        .and_then(|n| tz.from_local_datetime(&n).earliest())
        .map(|d| d.timestamp_millis())
}

impl Building {
    /// Ends the open bucket, if any, at `at` as a segment.
    fn close<Tz: chrono::TimeZone>(&mut self, at: i64, tz: &Tz) {
        if let Some(key) = self.cur.take() {
            self.lane.segs.push(LaneSeg {
                a: self.since,
                b: at,
                key,
                clock_range: format!("{}-{}", lane_clock(tz, self.since), lane_clock(tz, at)),
            });
        }
    }

    /// Applies one transition at `at`; a first stage change opens its `from` bucket at `t0`.
    fn apply<Tz: chrono::TimeZone>(&mut self, tr: &Transition, at: i64, t0: i64, tz: &Tz) {
        match tr.kind {
            "new" => {
                self.close(at, tz);
                self.cur = tr.to.clone();
                self.since = at;
            }
            "gone" => {
                self.close(at, tz);
                self.gone_at = Some(at);
            }
            _ => {
                if let Some(to) = &tr.to {
                    if self.cur.is_none() && self.lane.segs.is_empty() {
                        self.cur = tr.from.clone();
                        self.since = t0;
                    }
                    self.close(at, tz);
                    self.cur = Some(to.clone());
                    self.since = at;
                }
            }
        }
    }

    /// Ends the lane in the bucket `state.json` shows now for session `s`.
    fn close_live<Tz: chrono::TimeZone>(
        &mut self,
        s: &Value,
        bucket: &str,
        t0: i64,
        now: i64,
        tz: &Tz,
    ) {
        self.gone_at = None;
        if self.cur.is_none() {
            // Its first bucket starts where its age says; one after earlier segments, where the last ended.
            self.since = match self.lane.segs.last() {
                None => {
                    let age = (s["age_min"].as_f64().unwrap_or(0.0) * 60_000.0) as i64;
                    t0.max(now - age)
                }
                Some(g) => g.b,
            };
        }
        self.cur = Some(bucket.to_string());
        self.close(now, tz);
    }
}

/// The lanes being built, in first-seen order, found by target.
#[derive(Default)]
struct LaneBook {
    all: Vec<Building>,
    index: std::collections::HashMap<String, usize>,
}

impl LaneBook {
    fn get(&mut self, t: &str) -> &mut Building {
        let all = &mut self.all;
        let i = *self.index.entry(t.to_string()).or_insert_with(|| {
            all.push(Building {
                lane: Lane {
                    target: t.to_string(),
                    gone: false,
                    segs: vec![],
                },
                cur: None,
                since: 0,
                gone_at: None,
            });
            all.len() - 1
        });
        &mut self.all[i]
    }

    fn into_lanes(self) -> Vec<Lane> {
        self.all
            .into_iter()
            .map(|mut l| {
                l.lane.gone = l.gone_at.is_some();
                l.lane
            })
            .collect()
    }
}

/// One lane per session: its bucket over the last day, from the transitions, ending in the bucket
/// `state.json` shows now. A session whose first change in the window is a stage change was in
/// that change's `from` bucket before it. `now` is epoch ms and `tz` the zone watch.log's local
/// times were written in.
pub fn lanes<Tz: chrono::TimeZone>(
    state: &Value,
    transitions: &[Transition],
    now: i64,
    tz: &Tz,
) -> Lanes {
    let t0 = now - LANE_HOURS * 3_600_000;
    let mut book = LaneBook::default();
    for tr in transitions {
        if let Some(at) = lane_at(tz, &tr.ts).filter(|at| *at >= t0) {
            book.get(&tr.target).apply(tr, at, t0, tz);
        }
    }
    let mut live = std::collections::HashMap::<&str, &str>::new();
    for s in state["sessions"].as_array().into_iter().flatten() {
        let (Some(t), Some(b)) = (s["target"].as_str(), s["bucket"].as_str()) else {
            continue;
        };
        let t = agent_core::caller::base(t);
        live.insert(t, b);
        book.get(t).close_live(s, b, t0, now, tz);
    }
    let vocab = agent_core::vocab::Vocab::from_state(state);
    let key = |l: &Lane| {
        live.get(l.target.as_str())
            .map_or(usize::MAX, |b| vocab.rank(b))
    };
    let mut out = book.into_lanes();
    out.sort_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.target.cmp(&b.target)));
    Lanes {
        t0,
        until: now,
        lanes: out,
    }
}
