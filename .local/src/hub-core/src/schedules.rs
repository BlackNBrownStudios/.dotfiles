//! The Schedules tab, both surfaces: everything that runs on its own, one row each, and why it
//! exists. Four sources join here: GitHub schedules (`schedules-sync`'s state.json), agentctl
//! runners, systemd user timers and k8s CronJobs. A row's triage comes from `fleet-bench`, which
//! owns the route table and the red items; the watches behind a row are Sentinel's own files. A
//! source that cannot be read is named in `errors` and the rest still list.

use crate::display::Shown;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, FixedOffset, Local, Timelike};
use serde::{Deserialize, Serialize};

use crate::fleet::{self, runner, runner::Watch, Conf};
use crate::jobs::{self, Job, State};
use crate::prom::{self, Series};
use crate::queue;
use crate::reading::JobState;
use crate::reds::{self, Red, Route};
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::tasks;
use crate::vocab::Level;
use agent_core::fmt::age;

/// How far back a streak looks; agentctl's ledger and the journal both hold a week.
const WEEK: i64 = 7 * 86400;
/// The furthest `cron_next` looks: a month and a day covers a monthly cron.
const NEXT_MINUTES: i64 = 32 * 1440;
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const CI: &str = "ci";
const AGENTCTL: &str = "agentctl";
/// The schedule word of a runner with no timer, which another runner starts.
const ON_DEMAND: &str = "on demand";
const TIMER: &str = "timer";
/// How late GitHub may start a scheduled workflow: it queues them under load, often 10 to 30
/// minutes. 1h since 2026-11-12, low confidence, from one 10-minute cron read stale at 20 minutes.
/// Revisit when a CI row reads stale while its runs are only queued, or misses a real stop.
const CI_CRON_LATE_S: i64 = 3600;
const K8S: &str = "k8s";

/// One finished run, newest first on its row.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Run {
    pub at: Option<i64>,
    pub result: String,
    pub ok: Option<bool>,
    /// A CI run's failed jobs; empty while they are not known yet.
    pub failed: Vec<String>,
    /// Where the run opens; empty when it has no page.
    pub url: String,
    /// How long it ran, in seconds.
    pub took: Option<i64>,
}

/// One thing that runs on its own.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Schedule {
    /// `ci`, `agentctl`, `timer` or `k8s`.
    pub kind: String,
    /// The workflow, runner, timer or CronJob it names.
    #[serde(rename = "name")]
    pub id: String,
    /// How it stands: off, never, failing, stale or ok (`JobState::of`).
    pub state: JobState,
    /// The state's colour, so a surface need not know the words.
    pub state_level: Level,
    /// The streak's colour: red while the last runs failed (`streak < 0`), else plain.
    pub streak_level: Level,
    /// Why the state is what it is, when its runs alone do not say: `agentctl liveness`'s fault,
    /// or how long it has been quiet.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub state_why: Shown,
    /// A CI row's repository; empty on the others.
    pub repo: String,
    /// When, in words and local time.
    pub schedule: String,
    /// Why it exists. Empty is a gap to fill, drawn amber.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub purpose: Shown,
    pub last: Option<i64>,
    pub result: String,
    pub ok: Option<bool>,
    /// Finished runs in a row with the same outcome: above 0 green, below 0 red, 0 none known.
    pub streak: i32,
    /// The oldest run of a red streak.
    pub red_since: Option<i64>,
    /// The newest run that passed, and the newest that failed.
    pub ok_at: Option<i64>,
    pub fail_at: Option<i64>,
    /// How long the newest run took, in seconds.
    pub took: Option<i64>,
    /// Seconds between two starts, where the schedule says: stale past two of them.
    pub every: Option<i64>,
    /// An open red item (`<outcome> <slug>`), else the route a failure takes, else `-`.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub triage: Shown,
    pub next: Option<i64>,
    /// What one run is made of.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub inside: Shown,
    /// What starts it, as its source writes it.
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub before: Shown,
    /// What reads its result: Sentinel, the triage route, held queue items.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub after: Vec<Shown>,
    /// Each open red item, `<slug> (<outcome>)`.
    #[serde(deserialize_with = "crate::display::read::notes_kept")]
    pub open: Vec<Shown>,
    pub runs: Vec<Run>,
    /// The runner whose page (Sessions, Runners) this row opens instead of a detail of its own; empty if none.
    pub page: String,
    /// The detail's head: `red since 11-01, triage no fix ar-485, next 02:00`.
    pub status: String,
    /// `streak_text` for a surface that has only the JSON.
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub streak_word: Shown,
    /// The service it starts, as a red's `unit <name>` names it.
    unit: String,
    /// The words a watch's `where:` must all name to be about this row.
    words: Vec<String>,
    /// Turned off: a disabled runner, a suspended CronJob.
    off: bool,
    /// Seconds a run may be late past its two intervals before the row reads stale.
    grace: i64,
}

impl Schedule {
    fn streak_hue(streak: i32) -> Level {
        if streak < 0 {
            Level::Bad
        } else {
            Level::Ok
        }
    }

    /// The streak as the column shows it, empty with none.
    pub fn streak_text(&self) -> String {
        match self.streak {
            0 => String::new(),
            n if n < 0 => format!("red {}", -n),
            n => format!("green {n}"),
        }
    }

    /// Take `runs` as this row's history: its last result and its streak.
    fn settle(&mut self, mut runs: Vec<Run>) {
        runs.sort_by_key(|a| std::cmp::Reverse(a.at));
        if let Some(r) = runs.first() {
            self.last = r.at;
            self.result = r.result.clone();
            self.ok = r.ok;
        }
        (self.streak, self.red_since) = streak(&runs);
        self.streak_level = Self::streak_hue(self.streak);
        self.ok_at = runs.iter().find(|r| r.ok == Some(true)).and_then(|r| r.at);
        self.fail_at = runs.iter().find(|r| r.ok == Some(false)).and_then(|r| r.at);
        self.took = runs.first().and_then(|r| r.took);
        self.runs = runs;
    }

    /// Settle the state from what is known by `at`: stale when no run finished in two intervals.
    fn judge(&mut self, at: i64) {
        let quiet = self.last.map(|l| at - l);
        let overdue =
            matches!((quiet, self.every), (Some(q), Some(e)) if e > 0 && q > 2 * e + self.grace);
        self.state = JobState::of(self.off, self.last, self.streak < 0, overdue);
        if self.state == JobState::Stale && self.state_why.is_empty() {
            self.state_why = Shown::note(&format!(
                "no run in {}, and it starts every {}",
                age(quiet.unwrap_or(0)),
                age(self.every.unwrap_or(0))
            ));
        }
        self.state_level = self.state.level();
    }

    /// Fold an `agentctl liveness` fault into the state: a stalled or failed outcome, a conf that
    /// will not load, a timer not armed or a runner not running is failing, even on a row whose week of runs is empty, since the outcome
    /// on file is older than the ledger. Any other fault on a row that reads ok is stale; one on a
    /// row that has never run leaves it never, and an off one off.
    fn fault(&mut self, why: &str) {
        self.state_why = Shown::note(&format!("liveness: {why}"));
        let failed = [
            "STALLED",
            "FAILED",
            "invalid conf",
            "not armed",
            "not running",
        ]
        .iter()
        .any(|w| why.contains(w));
        self.state = match self.state {
            JobState::Ok | JobState::Stale | JobState::Never if failed => JobState::Failing,
            JobState::Ok => JobState::Stale,
            s => s,
        };
        self.state_level = self.state.level();
    }
}

impl Row for Schedule {
    // `result` and `repo` are last and undrawn: they filter and sort, and the rest line up with
    // the columns each surface draws.
    const COLUMNS: &'static [&'static str] = &[
        "kind", "name", "state", "schedule", "next", "last", "took", "passed", "failed", "streak",
        "triage", "result", "repo",
    ];
    const STATES: &'static [&'static str] = &[
        "all",
        JobState::Failing.word(),
        JobState::Stale.word(),
        JobState::Never.word(),
        JobState::Off.word(),
        JobState::Ok.word(),
        "no-purpose",
    ];
    const FACETS: &'static [&'static str] = &["kind", "state", "repo", "result"];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["state", "last", "streak"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (JobState::Failing.word(), JobState::Failing.means()),
        (JobState::Stale.word(), JobState::Stale.means()),
        (JobState::Never.word(), JobState::Never.means()),
        (JobState::Off.word(), JobState::Off.means()),
        (JobState::Ok.word(), JobState::Ok.means()),
    ];
    const TONES: &'static [(&'static str, Level)] = &[
        (JobState::Failing.word(), JobState::Failing.level()),
        (JobState::Stale.word(), JobState::Stale.level()),
        (JobState::Never.word(), JobState::Never.level()),
        (JobState::Ok.word(), JobState::Ok.level()),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "kind" => Val::dash(&self.kind),
            "name" => Val::dash(&self.id),
            "state" => Val::dash(self.state.word()),
            "schedule" => Val::dash(&self.schedule),
            "last" => Val::int(self.last),
            "took" => Val::int(self.took),
            "passed" => Val::int(self.ok_at),
            "failed" => Val::int(self.fail_at),
            "result" => Val::dash(&self.result),
            // Negated, so a header's first click (biggest first) puts the longest red on top.
            "streak" if self.streak != 0 => Val::Num(-f64::from(self.streak)),
            "triage" => Val::dash(self.triage.full()),
            "repo" => Val::dash(&self.repo),
            "next" => Val::int(self.next),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "no-purpose" => self.purpose.is_empty(),
            "all" => true,
            s => self.state.word() == s,
        }
    }

    /// The state sorts by how urgent it is, failing first.
    fn rank(&self, col: &str) -> Val {
        match col {
            "state" => Val::Num(self.state as u8 as f64),
            c => self.val(c),
        }
    }

    fn text(&self) -> String {
        [
            self.kind.as_str(),
            &self.id,
            self.state.word(),
            self.state_why.full(),
            &self.schedule,
            &self.result,
            self.triage.full(),
            &self.repo,
            self.purpose.full(),
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// Every schedule, exceptions first: failing, stale, never, then no purpose, then by kind and name.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Schedules {
    pub at: i64,
    /// `41 scheduled: 3 failing, 1 stale, 2 never ran, 4 off, 2 no purpose, CI read 4m ago`.
    #[serde(deserialize_with = "crate::display::read::sub")]
    pub summary: crate::display::Shown,
    pub rows: Vec<Schedule>,
    /// `<source>: <why>` for each source that could not be read.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
}

/// The newest-first runs' streak and, when red, when it began. A run that neither passed nor
/// failed (cancelled, blocked) neither extends nor ends one.
fn streak(runs: &[Run]) -> (i32, Option<i64>) {
    let mut decided = runs.iter().filter(|r| r.ok.is_some());
    let Some(first) = decided.next() else {
        return (0, None);
    };
    let (mut n, mut since) = (1, first.at);
    for r in decided.take_while(|r| r.ok == first.ok) {
        n += 1;
        since = r.at;
    }
    if first.ok == Some(true) {
        (n, None)
    } else {
        (-n, since)
    }
}

/// A local minute of the day as `HH:MM`.
fn hhmm(t: i32) -> String {
    let t = t.rem_euclid(1440);
    format!("{:02}:{:02}", t / 60, t % 60)
}

fn hourly(min: i32) -> String {
    if min == 0 {
        "hourly".into()
    } else {
        format!("hourly at :{min:02}")
    }
}

/// A UTC cron in words, in the zone `off` seconds east: `02:00 daily`, `05:30 Sat`, `every 15m`.
/// A shape with no short wording stays the cron, marked UTC.
pub fn cron_words(cron: &str, off: i32) -> String {
    cron_words_in(cron, off, "UTC")
}

/// A cron written in `zone` in words, `off` seconds east of that zone; a shape with no short
/// wording stays the cron, marked with its zone.
fn cron_words_in(cron: &str, off: i32, zone: &str) -> String {
    let raw = || format!("{cron} {zone}");
    let f: Vec<&str> = cron.split_whitespace().collect();
    let [m, h, "*", "*", dow] = f[..] else {
        return raw();
    };
    if let (Some(n), "*", "*") = (m.strip_prefix("*/"), h, dow) {
        return format!("every {n}m");
    }
    let Ok(min) = m.parse::<i32>() else {
        return raw();
    };
    if dow == "*" {
        if h == "*" {
            return hourly(min);
        }
        if let (Some(n), 0) = (h.strip_prefix("*/"), min) {
            return format!("every {n}h");
        }
    }
    let Some(hours) = h
        .split(',')
        .map(|x| x.parse::<i32>().ok())
        .collect::<Option<Vec<_>>>()
    else {
        return raw();
    };
    let mut local: Vec<i32> = hours.iter().map(|x| x * 60 + min + off / 60).collect();
    if dow == "*" {
        local.sort_by_key(|t| t.rem_euclid(1440));
        let times: Vec<String> = local.into_iter().map(hhmm).collect();
        return format!("{} daily", times.join(", "));
    }
    match (dow.parse::<i32>(), &local[..]) {
        (Ok(d), [t]) => {
            let day = (d + t.div_euclid(1440)).rem_euclid(7);
            format!("{} {}", hhmm(*t), DAYS[day as usize])
        }
        _ => raw(),
    }
}

/// Whether `v` is in one cron field: `*`, `N`, `A-B`, a `/step` on any of them, or a list. `first`
/// is the field's lowest value, where a `*/N` counts from: days and months start at 1.
fn fits(field: &str, v: u32, first: u32) -> bool {
    field.split(',').any(|p| {
        let (range, step) = p.split_once('/').unwrap_or((p, "1"));
        let step = step.parse::<u32>().unwrap_or(1).max(1);
        let (lo, hi) = match range.split_once('-') {
            Some((a, b)) => (a.parse().unwrap_or(u32::MAX), b.parse().unwrap_or(0)),
            None if range == "*" => (first, u32::MAX),
            None => {
                let n = range.parse().unwrap_or(u32::MAX);
                (n, if p.contains('/') { u32::MAX } else { n })
            }
        };
        (lo..=hi).contains(&v) && (v - lo).is_multiple_of(step)
    })
}

/// A UTC cron's starts walking minute by minute from `at` (exclusive) in the direction `step`
/// (60 forward, -60 back), up to `NEXT_MINUTES` of them: the one matcher `cron_next` and
/// `cron_prev` share.
fn cron_walk(cron: &str, at: i64, step: i64) -> Option<i64> {
    let f: Vec<&str> = cron.split_whitespace().collect();
    let [m, h, dom, mon, dow] = f[..] else {
        return None;
    };
    let floor = at - at.rem_euclid(60);
    let start = match (step > 0, floor < at) {
        (true, _) => floor + 60,
        (false, true) => floor,
        (false, false) => floor - 60,
    };
    (0..NEXT_MINUTES).map(|i| start + i * step).find(|&t| {
        DateTime::from_timestamp(t, 0).is_some_and(|d| {
            let w = d.weekday().num_days_from_sunday();
            let on_date = fits(dom, d.day(), 1);
            let on_weekday = fits(dow, w, 0) || (w == 0 && fits(dow, 7, 0));
            // Cron runs on either when both are restricted, and on both otherwise.
            let on_day = if dom != "*" && dow != "*" {
                on_date || on_weekday
            } else {
                on_date && on_weekday
            };
            fits(m, d.minute(), 0) && fits(h, d.hour(), 0) && fits(mon, d.month(), 1) && on_day
        })
    })
}

/// A UTC cron's next start after `at`.
pub fn cron_next(cron: &str, at: i64) -> Option<i64> {
    cron_walk(cron, at, 60)
}

/// A UTC cron's last start before `at`: when a run was last due.
pub fn cron_prev(cron: &str, at: i64) -> Option<i64> {
    cron_walk(cron, at, -60)
}

/// The seconds between the starts of `cron` around `at`: its last due minute to its next.
pub fn cron_every(cron: &str, at: i64) -> Option<i64> {
    Some(cron_next(cron, at)? - cron_prev(cron, at)?)
}

/// A timer's seconds between starts, from its last and next: none until it has fired once.
fn timer_every(t: &Listed) -> Option<i64> {
    Some(secs(t.next)? - secs(t.last)?).filter(|e| *e > 0)
}

/// A systemd `OnCalendar` in words: it is already local, unless it names its zone last, which the
/// words then name after the time (`10:00 UTC daily`). Shapes with no short wording stay as
/// written.
pub fn calendar_words(spec: &str) -> String {
    let s = spec.trim();
    if matches!(s, "minutely" | "hourly" | "daily" | "weekly" | "monthly") {
        return s.to_string();
    }
    let mut parts: Vec<&str> = s.split_whitespace().collect();
    let zone = parts.last().copied().filter(|z| {
        parts.len() > 1 && z.starts_with(|c: char| c.is_ascii_alphabetic()) && !z.contains(':')
    });
    if zone.is_some() {
        parts.pop();
    }
    let tz = zone.map(|z| format!(" {z}")).unwrap_or_default();
    let Some(time) = parts.pop() else {
        return s.to_string();
    };
    // `*-*-*` is every day; `*-*-02` the 2nd of each month; any other date stays as written.
    let mut month_day = None;
    if let Some(date) = parts.last().filter(|d| d.contains('-')) {
        match date.strip_prefix("*-*-").map(|d| (d, d.parse::<u32>())) {
            Some(("*", _)) => {}
            Some((_, Ok(n))) if (1..=31).contains(&n) => month_day = Some(n),
            _ => return s.to_string(),
        }
        parts.pop();
    }
    let day = parts.pop();
    if !parts.is_empty() || (day.is_some() && month_day.is_some()) {
        return s.to_string();
    }
    let (h, m) = match time.split(':').collect::<Vec<_>>()[..] {
        [h, m] | [h, m, "00"] => (h, m),
        _ => return s.to_string(),
    };
    let min = m.parse::<i32>().ok();
    if day.is_none() && month_day.is_none() {
        if let Some(words) = within_day(h, m, min, &tz) {
            return words;
        }
        if h.contains('/') {
            return s.to_string();
        }
    }
    let hours = h
        .split(',')
        .map(|x| x.parse::<i32>().ok())
        .collect::<Option<Vec<_>>>();
    match (hours, min) {
        (Some(hours), Some(min)) => {
            let times: Vec<String> = hours.iter().map(|x| hhmm(x * 60 + min)).collect();
            let when = match month_day {
                Some(n) => format!("monthly on the {}", ordinal(n)),
                None => day.unwrap_or("daily").to_string(),
            };
            format!("{}{tz} {when}", times.join(", "))
        }
        _ => s.to_string(),
    }
}

/// An `OnCalendar` time that repeats within the day, in words: `*:0/15` every 15m, `*:05` hourly at
/// :05, `00/6:17` (or `*/6:17`) every 6h at :17 from midnight, `02/6:00` every 6h from 02:00. The
/// hour steps name the zone; a minute step or an hourly mark is the same in any whole-hour zone.
/// None for any other time.
fn within_day(h: &str, m: &str, min: Option<i32>, tz: &str) -> Option<String> {
    match (h, m.split_once('/'), min) {
        ("*", Some((_, n)), _) => return Some(format!("every {}m", n.trim_start_matches('0'))),
        ("*", None, Some(min)) => return Some(hourly(min)),
        ("*", None, None) if m.contains(',') => {
            return Some(format!("hourly at :{}", m.replace(',', ", :")));
        }
        _ => {}
    }
    let (from, n) = h.split_once('/')?;
    let (n, min) = (n.trim_start_matches('0'), min?);
    Some(match from {
        "*" | "0" | "00" if min == 0 => format!("every {n}h{tz}"),
        "*" | "0" | "00" => format!("every {n}h at :{min:02}{tz}"),
        f => format!(
            "every {n}h from {}{tz}",
            hhmm(f.parse::<i32>().ok()? * 60 + min)
        ),
    })
}

/// `1st`, `2nd`, `3rd`, `11th`, `22nd`: a day of the month in words.
fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// `schedules-sync`'s state.json: the one parse of it, which the Schedules rows and
/// `pipelines` both read.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiState {
    pub generated_at: Option<String>,
    pub repos: Vec<CiRepo>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiRepo {
    pub repo: String,
    pub base: String,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    /// The scheduled workflows on the base.
    pub workflows: Vec<CiWorkflow>,
    /// The other workflow files on the base, path to blob sha.
    pub unscheduled: BTreeMap<String, String>,
    /// The repo's night set (`config/ci/nightly.json`); None when it has none.
    pub night: Option<NightSet>,
}

/// `config/ci/nightly.json` on a repo's base: workflow file name to the run title the nightly starts
/// first (`night`), starts once that step finished (`wide`), or holds back (`held`).
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct NightSet {
    pub night: BTreeMap<String, String>,
    pub wide: BTreeMap<String, String>,
    pub held: BTreeMap<String, String>,
    pub sha: String,
    /// Why the file did not read as a night set.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiWorkflow {
    pub path: String,
    #[serde(rename = "name")]
    pub workflow: String,
    /// Its `cron:` lines as the file writes them (`0 2 * * *`).
    #[serde(rename = "crons")]
    pub cron_specs: Vec<String>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub purpose: Option<Shown>,
    pub jobs: Vec<CiJob>,
    pub runs: Vec<CiRun>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiJob {
    pub id: String,
    #[serde(rename = "name")]
    pub job: Option<String>,
    /// The ids of the jobs it waits on.
    #[serde(rename = "needs")]
    pub deps: Vec<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiRun {
    pub url: String,
    pub created_at: Option<String>,
    pub ended_at: Option<String>,
    pub status: String,
    #[serde(rename = "conclusion")]
    pub result: Option<String>,
    /// None while the job archive lacks the run's attempt (schedules-sync writes null: unknown).
    pub failed_jobs: Option<Vec<String>>,
}

/// state.json's text parsed, or why it did not.
pub fn ci_state(text: &str) -> Result<CiState, String> {
    serde_json::from_str(text).map_err(|e| format!("state.json: {e}"))
}

/// Where `schedules-sync` writes state.json: `$SCHEDULES_STATE`, else under `home`.
pub fn state_path(home: &str) -> PathBuf {
    agent_core::paths::env_path("SCHEDULES_STATE").unwrap_or_else(|| {
        agent_core::paths::state_under(Path::new(home)).join("schedules/state.json")
    })
}

/// The job graph as its layers: `Plan -> PlayMode -> PlayMode report`.
pub fn layers(jobs: &[CiJob]) -> String {
    let mut depth: HashMap<&str, usize> = HashMap::new();
    // One pass settles at least one more layer, and there are at most as many layers as jobs.
    for _ in 0..jobs.len() {
        for j in jobs {
            let d = j
                .deps
                .iter()
                .filter_map(|n| depth.get(n.as_str()))
                .map(|d| d + 1)
                .max();
            depth.insert(&j.id, d.unwrap_or(0));
        }
    }
    let mut by: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for j in jobs {
        by.entry(depth[j.id.as_str()])
            .or_default()
            .push(j.job.as_deref().unwrap_or(&j.id));
    }
    let names: Vec<String> = by.values().map(|l| l.join(", ")).collect();
    names.join(" -> ")
}

/// The rows, when the state file was written, and the repos it could not read.
type CiRead = (Vec<Schedule>, Option<i64>, Vec<String>);

/// The GitHub rows, and when the state file was written. A workflow with no cron is not a
/// schedule; a run still going has no result yet.
fn ci_rows(text: &str, at: i64, off: i32) -> Result<CiRead, String> {
    let st = ci_state(text)?;
    let mut rows = vec![];
    let mut errors = vec![];
    for repo in st.repos {
        let short = repo
            .repo
            .rsplit('/')
            .next()
            .unwrap_or(&repo.repo)
            .to_string();
        if let Some(e) = repo.error.filter(|e| !e.is_empty()) {
            errors.push(format!("ci {short}: {}", e.full()));
        }
        for w in repo
            .workflows
            .into_iter()
            .filter(|w| !w.cron_specs.is_empty())
        {
            let words: Vec<String> = w.cron_specs.iter().map(|c| cron_words(c, off)).collect();
            let raw: Vec<String> = w
                .cron_specs
                .iter()
                .map(|c| format!("cron {c} UTC"))
                .collect();
            let file = w.path.rsplit('/').next().unwrap_or(&w.path).to_string();
            let mut row = Schedule {
                kind: CI.into(),
                id: format!("{short} / {}", w.workflow),
                repo: short.clone(),
                schedule: words.join(", "),
                purpose: w.purpose.unwrap_or_default(),
                next: w.cron_specs.iter().filter_map(|c| cron_next(c, at)).min(),
                every: w.cron_specs.iter().filter_map(|c| cron_every(c, at)).min(),
                grace: CI_CRON_LATE_S,
                inside: Shown::note(&layers(&w.jobs)),
                before: Shown::note_kept(&raw.join(", ")),
                words: vec![short.clone(), file],
                ..Default::default()
            };
            let runs = w
                .runs
                .into_iter()
                .filter(|r| r.status == "completed")
                .map(|r| {
                    let c = r.result.unwrap_or_default();
                    let (start, end) = (
                        r.created_at.as_deref().and_then(fleet::ts),
                        r.ended_at.as_deref().and_then(fleet::ts),
                    );
                    Run {
                        at: end.or(start),
                        took: start.zip(end).map(|(s, e)| e - s).filter(|t| *t >= 0),
                        ok: jobs::conclusion_ok(&c),
                        result: c,
                        failed: r.failed_jobs.unwrap_or_default(),
                        url: r.url,
                    }
                })
                .collect();
            row.settle(runs);
            rows.push(row);
        }
    }
    Ok((rows, st.generated_at.as_deref().and_then(fleet::ts), errors))
}

/// `name`'s finished runs among `jobs`.
fn runs_of(jobs: &[Job], name: &str) -> Vec<Run> {
    jobs.iter()
        .filter(|j| j.job == name && j.state == State::Done)
        .map(|j| Run {
            at: j.finished.or(j.started),
            result: j.result.clone(),
            ok: j.ok,
            took: j
                .secs
                .or_else(|| j.started.zip(j.finished).map(|(s, f)| f - s)),
            ..Default::default()
        })
        .collect()
}

/// `systemctl list-timers -o json`, one timer: times in microseconds, 0 or null for none.
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Listed {
    unit: String,
    activates: String,
    next: Option<u64>,
    last: Option<u64>,
}

fn secs(us: Option<u64>) -> Option<i64> {
    us.filter(|&t| t > 0).map(|t| (t / 1_000_000) as i64)
}

/// The runners with a schedule, a disabled one as off, plus the ones another runner starts once
/// they have reported (a run this week, or a liveness fault), as `agentctl liveness` counts its
/// roster. Their history lives on their runner page (Sessions, Runners), so a row carries only the summary and opens
/// that page. A run older than the ledger's week still counts as a run, from the timer's last
/// fire, with its verdict left to liveness.
fn agentctl_rows(
    confs: Vec<Conf>,
    runs: &[Job],
    timers: &[Listed],
    faulted: &HashMap<String, String>,
) -> Vec<Schedule> {
    confs
        .into_iter()
        .filter(|c| {
            !c.schedule.is_empty()
                || (c.enabled
                    && (faulted.contains_key(&c.runner) || runs.iter().any(|j| j.job == c.runner)))
        })
        .map(|c| {
            let unit = format!("agentctl@{}.service", c.runner);
            let timer = timers.iter().find(|t| t.activates == unit);
            let kicked = c.schedule.is_empty();
            let mut row = Schedule {
                kind: AGENTCTL.into(),
                schedule: if kicked {
                    ON_DEMAND.into()
                } else {
                    calendar_words(&c.schedule)
                },
                purpose: Shown::note(c.description.full()),
                next: timer.and_then(|t| secs(t.next)).filter(|_| c.enabled),
                every: timer.and_then(timer_every),
                off: !c.enabled,
                before: Shown::note_kept(&if kicked {
                    "no timer: another runner starts it".to_string()
                } else {
                    format!("OnCalendar {}", c.schedule)
                }),
                page: c.runner.clone(),
                words: vec![c.runner.clone()],
                id: c.runner,
                unit,
                ..Default::default()
            };
            row.settle(runs_of(runs, &row.id));
            row.runs.clear();
            if row.last.is_none() {
                row.last = timer.and_then(|t| secs(t.last));
            }
            row
        })
        .collect()
}

/// One unit's `systemctl show` properties, in order. A property can repeat.
type Props = Vec<(String, String)>;

/// `systemctl show` output: each unit's properties by its `Id`.
fn parse_show(text: &str) -> HashMap<String, Props> {
    text.split("\n\n")
        .filter_map(|b| {
            let kv: Props = b
                .lines()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let id = kv.iter().find(|(k, _)| k == "Id")?.1.clone();
            Some((id, kv))
        })
        .collect()
}

fn prop<'a>(kv: Option<&'a Props>, key: &str) -> &'a str {
    kv.and_then(|kv| kv.iter().find(|(k, _)| k == key))
        .map_or("", |(_, v)| v.as_str())
}

/// A unit's own Description. systemd falls back to the unit's name, which says nothing.
fn described(kv: Option<&Props>) -> &str {
    let d = prop(kv, "Description");
    if d == prop(kv, "Id") {
        ""
    } else {
        d
    }
}

/// A timer's triggers as words and as written, from `TimersCalendar={ OnCalendar=x ; ... }` and
/// `TimersMonotonic={ OnUnitActiveUSec=5min ; ... }`.
fn triggers(kv: Option<&Props>) -> (String, String) {
    let (mut words, mut raw) = (vec![], vec![]);
    for (k, v) in kv.into_iter().flatten() {
        if k != "TimersCalendar" && k != "TimersMonotonic" {
            continue;
        }
        let inner = v.trim_start_matches("{ ");
        let Some((key, rest)) = inner.split_once('=') else {
            continue;
        };
        let value = rest.split(" ;").next().unwrap_or(rest).trim();
        raw.push(format!("{key} {value}"));
        match key {
            "OnCalendar" => words.push(calendar_words(value)),
            "OnUnitActiveUSec" | "OnUnitInactiveUSec" => words.push(format!("every {value}")),
            _ => {}
        }
    }
    if words.is_empty() {
        words.clone_from(&raw);
    }
    (words.join(", "), raw.join(", "))
}

/// The command in `ExecStart={ path=... ; argv[]=<command> ; ... }`, with the home folded.
fn exec(kv: Option<&Props>, home: &str) -> String {
    let e = prop(kv, "ExecStart");
    let cmd = e
        .split_once("argv[]=")
        .and_then(|(_, r)| r.split(" ;").next())
        .unwrap_or("")
        .trim();
    match cmd.strip_prefix(home) {
        Some(r) if !home.is_empty() => format!("~{r}"),
        _ => cmd.to_string(),
    }
}

/// The user timers agentctl does not own. A run the journal does not hold still shows, from
/// systemd's own last start and result, as a streak of one.
fn timer_rows(
    listed: &[Listed],
    timers: &HashMap<String, Props>,
    services: &HashMap<String, Props>,
    runs: &[Job],
    home: &str,
) -> Vec<Schedule> {
    listed
        .iter()
        .filter(|t| !t.activates.starts_with("agentctl@"))
        .map(|t| {
            let (tk, sk) = (timers.get(&t.unit), services.get(&t.activates));
            let name = t.unit.strip_suffix(".timer").unwrap_or(&t.unit).to_string();
            let (schedule, before) = triggers(tk);
            let purpose = Some(described(tk))
                .filter(|d| !d.is_empty())
                .unwrap_or(described(sk));
            let mut row = Schedule {
                kind: TIMER.into(),
                schedule,
                purpose: Shown::note(purpose),
                next: secs(t.next),
                every: timer_every(t),
                inside: Shown::note_kept(&exec(sk, home)),
                before: Shown::note_kept(&before),
                unit: t.activates.clone(),
                words: vec![name.clone()],
                id: name,
                ..Default::default()
            };
            let service = t.activates.strip_suffix(".service").unwrap_or(&t.activates);
            row.settle(runs_of(runs, service));
            if row.last.is_none() {
                row.last = secs(t.last);
                if row.last.is_some() {
                    row.result = prop(sk, "Result").to_string();
                    row.ok = Some(row.result == "success");
                    row.streak = if row.ok == Some(true) { 1 } else { -1 };
                    row.streak_level = Schedule::streak_hue(row.streak);
                    row.red_since = row.last.filter(|_| row.streak < 0);
                    (row.ok_at, row.fail_at) = if row.streak > 0 {
                        (row.last, None)
                    } else {
                        (None, row.last)
                    };
                }
            }
            row
        })
        .collect()
}

/// The k8s Prometheus series `k8s_rows` joins, each keyed by namespace and cronjob.
#[derive(Default)]
struct Cron {
    info: Vec<Series>,
    next: Vec<Series>,
    suspended: Vec<Series>,
    annotations: Vec<Series>,
    /// When the controller last started it: a run older than the journal's week.
    last: Vec<Series>,
    /// When one of its Jobs last succeeded, the verdict on that start.
    passed: Vec<Series>,
}

/// The CronJobs kube-state-metrics reports. A cron is UTC (the controller's zone) unless its
/// `spec.timeZone`, the `timezone` label, names another; one in this machine's own zone `local` reads in words, one
/// in another zone stays the cron with its zone named, since no zone table is read here. The
/// purpose is the `description` annotation, once its allowlist exposes it.
fn k8s_rows(c: &Cron, runs: &[Job], at: i64, off: i32, local: &str) -> Vec<Schedule> {
    fn find<'a>(of: &'a [Series], ns: &str, job: &str) -> Option<&'a Series> {
        of.iter()
            .find(|s| s.label("namespace") == ns && s.label("cronjob") == job)
    }
    let mut seen: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
    for s in &c.info {
        seen.insert(
            (s.label("namespace").into(), s.label("cronjob").into()),
            (s.label("schedule").into(), s.label("timezone").into()),
        );
    }
    seen.into_iter()
        .map(|((ns, job), (cron, zone))| {
            let zone = match zone.as_str() {
                // `local` is no timeZone set: the controller's zone, UTC on these clusters.
                "" | "local" | "Etc/UTC" => "UTC".to_string(),
                _ => zone,
            };
            let words = match zone.as_str() {
                "UTC" => cron_words(&cron, off),
                z if z == local => cron_words_in(&cron, 0, z),
                z => format!("{cron} {z}"),
            };
            let suspended = find(&c.suspended, &ns, &job).and_then(|s| s.value) == Some(1.0);
            let name = format!("{ns}/{job}");
            let mut row = Schedule {
                kind: K8S.into(),
                schedule: format!("{words}{}", if suspended { ", suspended" } else { "" }),
                purpose: Shown::note(
                    find(&c.annotations, &ns, &job)
                        .map_or("", |s| s.label("annotation_description")),
                ),
                next: find(&c.next, &ns, &job)
                    .and_then(|s| s.value)
                    .filter(|_| !suspended)
                    .map(|v| v as i64),
                every: cron_every(&cron, at),
                off: suspended,
                before: Shown::note_kept(&format!("cron {cron} {zone}")),
                words: vec![job.clone()],
                id: name,
                ..Default::default()
            };
            row.settle(runs_of(runs, &row.id));
            if row.last.is_none() {
                let at_of = |of: &[Series]| {
                    find(of, &ns, &job)
                        .and_then(|s| s.value)
                        .map(|v| v as i64)
                        .filter(|t| *t > 0)
                };
                let running = runs
                    .iter()
                    .any(|j| j.job == row.id && j.state == State::Running);
                verdict_of_start(&mut row, at_of(&c.last), at_of(&c.passed), running);
            }
            row
        })
        .collect()
}

/// Whether `text` has `word` on its own: `unity-core` is not in `unity-core-playground`.
fn mentions(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(word).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(part)
            && !text[i + word.len()..].chars().next().is_some_and(part)
    })
}

/// Whether the watch looks at this row: it shares the row's name, or its `where:` names all the
/// row's words. Only the `where:`: the rest of a watch file mentions tools it runs and fixes it
/// suggests, and none of those is what the watch looks at.
fn about(row: &Schedule, watch: &Watch) -> bool {
    watch.watch == row.id || row.words.iter().all(|w| mentions(watch.place.full(), w))
}

/// What `fleet-bench` calls `row`'s failures, its watches first: a red's `red`, a route's key.
fn red_keys(row: &Schedule, mine: &[&Watch]) -> Vec<String> {
    let mut keys: Vec<String> = mine.iter().map(|w| format!("watch {}", w.watch)).collect();
    if row.kind == AGENTCTL {
        keys.push(format!("runner {}", row.id));
    }
    if !row.unit.is_empty() {
        keys.push(format!("unit {}", row.unit));
    }
    keys
}

/// What `nightly:<repo>` holds keep back. Held work is a board row carrying its gate as
/// `#nightly/<repo>`, or `#nightly/<repo>/<day>` for the night of that day (agent-queue
/// `gate_board_tag`); a promoted row is a queued item that keeps the gate as its `nightly:<repo>`
/// tag, which agent-queue judges again on each new day. Repos are lower-cased, as the board's tags.
#[derive(Debug, Default)]
struct Held {
    /// Queued items, by repo.
    queued: HashMap<String, usize>,
    /// Open, unstarted board rows: (repo, day), the day empty for an undated gate.
    rows: Vec<(String, String)>,
}

impl Held {
    fn read(queued: &[queue::Item], board: Option<&tasks::Feed>) -> Held {
        let mut held = Held::default();
        for t in queued.iter().flat_map(|i| i.tag_list()) {
            if let Some(repo) = t.strip_prefix("nightly:") {
                *held.queued.entry(repo.to_lowercase()).or_default() += 1;
            }
        }
        let rows = board.map_or(&[][..], |f| &f.rows[..]);
        for gate in rows
            .iter()
            .filter(|r| !r.doing())
            .flat_map(|r| &r.tags)
            .filter_map(|t| t.strip_prefix("nightly/"))
        {
            let (repo, day) = gate.split_once('/').unwrap_or((gate, ""));
            held.rows.push((repo.to_lowercase(), day.to_string()));
        }
        held
    }

    /// The items `nightly:<repo>`'s run on local day `night` (`YYYY-MM-DD`) releases: the queued
    /// ones, the undated rows, and the rows dated that day. A row dated earlier is already clear,
    /// one dated later waits for its own night.
    fn count(&self, repo: &str, night: &str) -> usize {
        let repo = repo.to_lowercase();
        let rows = self
            .rows
            .iter()
            .filter(|(r, d)| *r == repo && (d.is_empty() || d == night))
            .count();
        self.queued.get(&repo).copied().unwrap_or(0) + rows
    }
}

/// Fill what depends on the rest of the fleet: the triage word, the open reds, and After.
fn join(
    row: &mut Schedule,
    mine: &[&Watch],
    routes: &HashMap<String, Route>,
    reds: &[Red],
    held: &Held,
    night: &str,
) {
    let keys = red_keys(row, mine);
    let open: Vec<&Red> = reds.iter().filter(|r| keys.contains(&r.red_key)).collect();
    row.open = open
        .iter()
        .map(|r| Shown::note_kept(&format!("{} ({})", r.slug, r.result)))
        .collect();
    let route = keys.iter().find_map(|k| routes.get(k));
    row.triage = Shown::note_kept(&match (open.first(), &route) {
        (Some(r), _) => format!("{} {}", r.result, r.slug),
        (None, Some(r)) => r.word(),
        _ => "-".into(),
    });
    row.after = mine
        .iter()
        .map(|w| {
            let tripped = if w.state == "TRIP" { ", tripped" } else { "" };
            Shown::note_kept(&format!(
                "Sentinel {} (pages {}{tripped})",
                w.watch, w.severity
            ))
        })
        .collect();
    if let Some(r) = route {
        row.after
            .push(Shown::note_kept(&format!("triage {}", r.word())));
        for t in r
            .tags
            .split_whitespace()
            .filter(|t| t.starts_with("nightly:"))
        {
            let n = held.count(&t["nightly:".len()..], night);
            row.after
                .push(Shown::note_kept(&format!("{t} releases {n} held items")));
        }
    }
}

pub(crate) fn local(t: i64, off: i32, fmt: &str) -> String {
    let zone = FixedOffset::east_opt(off).unwrap_or(FixedOffset::east_opt(0).expect("UTC"));
    DateTime::from_timestamp(t, 0)
        .map(|d| d.with_timezone(&zone).format(fmt).to_string())
        .unwrap_or_default()
}

/// The detail's head line: how it stands, what is on it, when it next runs.
fn status(row: &Schedule, at: i64, off: i32) -> String {
    let mut parts = vec![match (row.state, row.red_since) {
        (JobState::Failing, Some(t)) => format!("failing since {}", local(t, off, "%m-%d")),
        (JobState::Never, _) => "never ran".to_string(),
        (s, _) => s.word().to_string(),
    }];
    if !row.state_why.is_empty() {
        parts.push(row.state_why.full().to_string());
    }
    if row.triage.full() != "-" {
        parts.push(format!("triage {}", row.triage.full()));
    }
    if let Some(t) = row.next {
        let fmt = if t - at < 86400 {
            "%H:%M"
        } else {
            "%m-%d %H:%M"
        };
        parts.push(format!("next {}", local(t, off, fmt)));
    }
    parts.join(", ")
}

/// Exceptions first (failing, stale, never, then no purpose), then the soonest to run, those
/// with no next start last, then a stable order.
fn rank(rows: &mut [Schedule]) {
    let weight = |r: &Schedule| match r.state {
        JobState::Failing | JobState::Stale | JobState::Never => r.state as u8,
        JobState::Ok if r.purpose.is_empty() => JobState::Never as u8 + 1,
        s => s as u8 + 1,
    };
    let key = |r: &Schedule| (weight(r), r.next.unwrap_or(i64::MAX));
    rows.sort_by(|a, b| (key(a), &a.kind, &a.id).cmp(&(key(b), &b.kind, &b.id)));
}

fn summary(rows: &[Schedule], ci_at: Option<i64>, at: i64) -> String {
    let n = |s: JobState| rows.iter().filter(|r| r.state == s).count();
    let gaps = rows.iter().filter(|r| r.purpose.is_empty()).count();
    let read = ci_at.map_or("CI not read".to_string(), |t| {
        format!("CI read {} ago", age(at - t))
    });
    format!(
        "{} scheduled: {} failing, {} stale, {} never ran, {} off, {gaps} no purpose, {read}",
        rows.len(),
        n(JobState::Failing),
        n(JobState::Stale),
        n(JobState::Never),
        n(JobState::Off),
    )
}

/// `agentctl liveness`'s faults by runner, from its `<runner>: <fault>` lines; the fleet-wide
/// `fleet:` lines belong to the fleet-liveness watch. It exits 1 when it names any.
fn parse_liveness(out: &str) -> HashMap<String, String> {
    out.lines()
        .filter_map(|l| l.split_once(": "))
        .filter(|(n, _)| *n != "fleet" && !n.contains(' '))
        .map(|(n, why)| (n.to_string(), why.trim().to_string()))
        .collect()
}

/// `systemctl --user show` for `units`, or nothing with none to ask about.
fn show(
    runner: &dyn Runner,
    units: &[&str],
    props: &str,
) -> Result<HashMap<String, Props>, String> {
    if units.is_empty() {
        return Ok(HashMap::new());
    }
    let mut argv: Vec<String> = ["systemctl", "--user", "show", "-p", props]
        .map(String::from)
        .to_vec();
    argv.extend(units.iter().map(|u| u.to_string()));
    runner.run(&argv).map(|o| parse_show(&o))
}

/// `r`'s value, or its error noted under `src` and nothing.
fn noted<T: Default>(r: Result<T, String>, src: &str, errors: &mut Vec<String>) -> T {
    r.unwrap_or_else(|e| {
        errors.push(format!("{src}: {e}"));
        T::default()
    })
}

fn tagged(found: Vec<String>, src: &str, errors: &mut Vec<String>) {
    errors.extend(found.into_iter().map(|e| format!("{src}: {e}")));
}

/// The k8s rows and what went wrong reading them.
fn read_k8s(at: i64, off: i32) -> (Vec<Schedule>, Vec<String>) {
    let mut errors = vec![];
    let cron = match prom::base() {
        Ok(base) => {
            let mut q = |m: &str| noted(prom::instant(&base, m), "k8s", &mut errors);
            Cron {
                info: q("kube_cronjob_info"),
                next: q("kube_cronjob_next_schedule_time"),
                suspended: q("kube_cronjob_spec_suspend"),
                annotations: q("kube_cronjob_annotations"),
                last: q("kube_cronjob_status_last_schedule_time"),
                passed: q("kube_cronjob_status_last_successful_time"),
            }
        }
        Err(e) => {
            errors.push(format!("k8s: {e}"));
            Cron::default()
        }
    };
    let (runs, e) = jobs::k8s_runs(at, at - WEEK);
    tagged(e, "k8s", &mut errors);
    (k8s_rows(&cron, &runs, at, off, &local_zone()), errors)
}

/// A CronJob with no run in the journal's week: its last start, judged by its last success from
/// kube-state-metrics. A start with no success at or after it failed, unless it is still running;
/// a start alone is never read as a pass.
fn verdict_of_start(row: &mut Schedule, last: Option<i64>, passed: Option<i64>, running: bool) {
    row.last = last;
    row.ok_at = passed;
    match (last, passed) {
        (Some(l), Some(p)) if p >= l => {
            (row.streak, row.ok, row.result) = (1, Some(true), "succeeded".into());
        }
        (Some(l), _) if !running => {
            (row.streak, row.ok, row.red_since) = (-1, Some(false), Some(l));
            row.fail_at = Some(l);
            row.result = "no success since this start".into();
        }
        _ => {}
    }
}

/// This machine's zone name, from `TZ` or the `/etc/localtime` link; empty when neither says.
fn local_zone() -> String {
    if let Some(tz) = std::env::var("TZ").ok().filter(|t| !t.is_empty()) {
        return tz.trim_start_matches(':').to_string();
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            let p = p.to_string_lossy().into_owned();
            p.split_once("zoneinfo/").map(|(_, z)| z.to_string())
        })
        .unwrap_or_default()
}

/// Every timer systemd lists.
fn list_timers(runner: &dyn Runner) -> Result<Vec<Listed>, String> {
    runner
        .run(&["systemctl", "--user", "list-timers", "--all", "-o", "json"].map(String::from))
        .and_then(|o| serde_json::from_str(&o).map_err(|e| format!("list-timers: {e}")))
}

/// When an agentctl runner starts, as its Schedules row says it.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Starts {
    #[serde(rename = "name")]
    pub runner: String,
    /// Its `OnCalendar` in words.
    pub schedule: String,
    pub next: Option<i64>,
    /// When its timer last fired.
    pub fired: Option<i64>,
}

/// The runners `names`' starts, from their confs and systemd's timers alone: the part of `read`
/// another view needs without its Prometheus, triage and queue reads. A runner that is not
/// there, or has no schedule, is named in the errors.
pub fn runner_starts(
    paths: &fleet::Paths,
    runner: &dyn Runner,
    names: &[&str],
) -> (Vec<Starts>, Vec<String>) {
    if names.is_empty() {
        return (vec![], vec![]);
    }
    let mut errors = vec![];
    let listed = noted(list_timers(runner), "timers", &mut errors);
    let (confs, e) = fleet::read_confs(&paths.agents, &paths.jobs.agentctl);
    tagged(e, "agentctl", &mut errors);
    let confs = confs
        .into_iter()
        .filter(|c| c.enabled && names.contains(&c.runner.as_str()))
        .collect();
    let out: Vec<Starts> = agentctl_rows(confs, &[], &listed, &HashMap::new())
        .into_iter()
        .map(|r| Starts {
            fired: listed
                .iter()
                .find(|t| t.activates == r.unit)
                .and_then(|t| secs(t.last)),
            runner: r.id,
            schedule: r.schedule,
            next: r.next,
        })
        .collect();
    for n in names
        .iter()
        .filter(|n| !out.iter().any(|s| s.runner == **n))
    {
        errors.push(format!(
            "agentctl: {n} is not an enabled runner with a schedule"
        ));
    }
    (out, errors)
}

/// Every timer systemd lists, the rows of those agentctl does not own, and what went wrong.
fn read_timers(
    runner: &dyn Runner,
    at: i64,
    home: &str,
) -> (Vec<Listed>, Vec<Schedule>, Vec<String>) {
    let mut errors = vec![];
    let listed: Vec<Listed> = noted(list_timers(runner), "timers", &mut errors);
    let plain: Vec<&Listed> = listed
        .iter()
        .filter(|t| !t.activates.starts_with("agentctl@"))
        .collect();
    let units: Vec<&str> = plain.iter().map(|t| t.unit.as_str()).collect();
    let services: Vec<&str> = plain.iter().map(|t| t.activates.as_str()).collect();
    let timers = noted(
        show(
            runner,
            &units,
            "Id,Description,TimersCalendar,TimersMonotonic",
        ),
        "timers",
        &mut errors,
    );
    let ran = noted(
        show(runner, &services, "Id,Description,Result,ExecStart"),
        "timers",
        &mut errors,
    );
    let (runs, e) = jobs::timer_runs(at - WEEK, at);
    tagged(e, "timers", &mut errors);
    let rows = timer_rows(&listed, &timers, &ran, &runs, home);
    (listed, rows, errors)
}

/// Every schedule the four sources know of. They read at once, as `jobs::collect` does: only the
/// triage routes wait, on the rows they are asked about.
pub fn read(paths: &fleet::Paths, runner: &(dyn Runner + Sync)) -> Schedules {
    read_with(paths, runner, || reds::read(runner).map(|r| r.open))
}

/// As `read`, with the open reds from `reds`, run beside the other sources: agent-web's Alerts tab
/// and the hub's Home pass hand in the reads they share, so the slowest source (`fleet-bench
/// reds`) runs once for both.
pub fn read_with(
    paths: &fleet::Paths,
    runner: &(dyn Runner + Sync),
    reds: impl FnOnce() -> Result<Vec<Red>, String> + Send,
) -> Schedules {
    let at = jobs::now();
    let off = Local::now().offset().local_minus_utc();
    let home = std::env::var("HOME").unwrap_or_default();
    let mut errors = vec![];
    let mut rows = vec![];

    let (timers, k8s, reds, queued, board, live) = std::thread::scope(|s| {
        let timers = s.spawn(|| read_timers(runner, at, &home));
        let k8s = s.spawn(|| read_k8s(at, off));
        let reds = s.spawn(reds);
        let queued = s.spawn(|| queue::list(runner, "queued"));
        let board = s.spawn(|| tasks::feed(runner));
        let live = s.spawn(|| {
            runner
                .output(&["agentctl", "liveness", "--peek"].map(String::from))
                .map(|(_, out)| parse_liveness(&out))
        });
        let gone = || "panicked".to_string();
        (
            timers
                .join()
                .unwrap_or_else(|_| (vec![], vec![], vec![gone()])),
            k8s.join().unwrap_or_else(|_| (vec![], vec![gone()])),
            reds.join().unwrap_or_else(|_| Err(gone())),
            queued.join().unwrap_or_else(|_| Err(gone())),
            board.join().unwrap_or_else(|_| Err(gone())),
            live.join().unwrap_or_else(|_| Err(gone())),
        )
    });

    let state = state_path(&home);
    let ci = std::fs::read_to_string(&state)
        .map_err(|e| format!("{}: {e}", state.display()))
        .and_then(|t| ci_rows(&t, at, off));
    let ci_at = match ci {
        Ok((r, generated, e)) => {
            rows.extend(r);
            errors.extend(e);
            generated
        }
        Err(e) => {
            errors.push(format!("ci: {e}"));
            None
        }
    };

    let (listed, timer_rows, e) = timers;
    errors.extend(e);
    let (confs, e) = fleet::read_confs(&paths.agents, &paths.jobs.agentctl);
    tagged(e, "agentctl", &mut errors);
    let (runs, e) = jobs::agentctl_runs(&paths.jobs, at - WEEK);
    tagged(e, "agentctl", &mut errors);
    let live = noted(live, "liveness", &mut errors);
    rows.extend(agentctl_rows(confs, &runs, &listed, &live));
    rows.extend(timer_rows);
    let (k8s_rows, e) = k8s;
    rows.extend(k8s_rows);
    errors.extend(e);

    let (dir, sentinel) = runner::watch_dirs(&home, |k| std::env::var(k).unwrap_or_default());
    let watches = noted(runner::watches(&dir, &sentinel), "sentinel", &mut errors);
    let mine: Vec<Vec<&Watch>> = rows
        .iter()
        .map(|r| watches.iter().filter(|w| about(r, w)).collect())
        .collect();

    let keys: Vec<String> = rows
        .iter()
        .zip(&mine)
        .flat_map(|(r, m)| red_keys(r, m))
        .collect();
    let routes = noted(reds::routes(keys), "triage routes", &mut errors);
    // reds::read words its own error (`fleet-bench reds: ...`).
    let reds = reds.unwrap_or_else(|e| {
        errors.push(e);
        vec![]
    });
    let queued = noted(queued, "queue", &mut errors);
    let board = board.map_err(|e| errors.push(format!("board: {e}"))).ok();
    let held = Held::read(&queued, board.as_ref());
    let today = local(at, off, "%Y-%m-%d");

    for (row, m) in rows.iter_mut().zip(&mine) {
        row.judge(at);
        if let Some(why) = live.get(&row.id).filter(|_| row.kind == AGENTCTL) {
            row.fault(why);
        }
        // The night a held item waits for: the day of the row's next run, else today.
        let night = row
            .next
            .map_or_else(|| today.clone(), |t| local(t, off, "%Y-%m-%d"));
        join(row, m, &routes, &reds, &held, &night);
        row.status = status(row, at, off);
        row.streak_word = Shown::chip(&row.streak_text());
    }
    rank(&mut rows);
    Schedules {
        at,
        summary: Shown::sub(&summary(&rows, ci_at, at)),
        rows,
        errors: crate::display::Shown::notes(errors),
    }
}

#[cfg(test)]
mod tests;
