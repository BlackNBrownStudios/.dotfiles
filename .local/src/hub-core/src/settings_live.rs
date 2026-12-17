//! The Settings tab's live switches: the fleet's state that already has a writer of its own, so the
//! page reads it and calls that writer instead of keeping a registry row. Holds (`agent-hold`, the
//! `runners` hold included; a stage's hold is its switch on the Flow tab's connector, so Settings
//! names it there and lists only the rest, ar-7723), the machine mode (`machine-mode`) and a Sentinel watch's
//! pause and quarantine (`watch-companion-loop pause|resume|quarantine|unquarantine`). Each section is
//! read on its own and carries its own error, so one unreadable store never hides the rest; a write is checked here against what was just
//! read (a hold that exists and is not a claim, a mode the modes file lists, a watch that is there)
//! before an argv is built. The page is drawn once for agent-web and the hub TUI.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::holds::{self, Hold};
use crate::session_actions::{argv as argv_of, Runner};
use crate::settings::at;
use crate::vocab::Level;

/// How long the page's hold lasts, in hours; `agent-hold` takes at most 24.
pub const HOLD_HOURS: [u32; 4] = [1, 4, 12, 24];
/// The `hours` of a hold the human keeps until they release it (`agent-hold set --until released`).
pub const UNTIL_RELEASED: &str = "released";
/// The longest a reason runs, in characters.
const REASON_MAX: usize = 200;
/// Who the page signs a reason as when none is typed.
const DEFAULT_REASON: &str = "set from agent-web Settings";
/// How long the page's quarantine of a red watch lasts, in hours; `watch-companion-loop` takes at most
/// `SENTINEL_QUARANTINE_MAX` (7 days).
pub const QUARANTINE_HOURS: [u32; 4] = [4, 24, 72, 168];
/// The owner a quarantine from the page carries: the human at the page.
const QUARANTINE_OWNER: &str = "human";

/// Where each store is.
#[derive(Clone, Debug)]
pub struct Paths {
    pub holds: PathBuf,
    /// Sentinel's manifests, and the state its loop writes.
    pub watches: PathBuf,
    pub state: PathBuf,
    /// Each watch's quarantine, in the store (`fleet::runner::quarantine_dir`).
    pub quarantine: PathBuf,
    /// The stage registry (`agent_core::stages::file`).
    pub stages: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let (watches, state) = crate::alerts::watch_dirs();
        let home = std::env::var("HOME").unwrap_or_default();
        Paths {
            holds: holds::dir(),
            watches,
            state,
            quarantine: crate::fleet::runner::quarantine_dir(&home, |k| {
                std::env::var(k).unwrap_or_default()
            }),
            stages: agent_core::stages::file(),
        }
    }
}

/// One hold in force.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HoldRow {
    pub resource: String,
    /// `load`, `resource` or `claim`.
    pub kind: String,
    pub by: String,
    pub since: String,
    /// When it ends on its own, `-` for a hold only a release ends.
    pub until: String,
    pub reason: Shown,
    /// A claim is one session's, released only by its holder.
    pub can_release: bool,
    /// `warn` for a hold that has stood past `holds::STANDING_SECS` with no until.
    pub level: &'static str,
    /// `since` and `until` as epoch seconds, what the table sorts them by.
    #[serde(skip)]
    pub since_at: Option<i64>,
    #[serde(skip)]
    pub until_at: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Holds {
    pub error: Option<Shown>,
    pub rows: Vec<HoldRow>,
    /// What a hold lasts, in hours, for the picker.
    pub hours: Vec<u32>,
    /// The stage holds in force, left out of `rows`: each is its stage's switch, shown and changed on
    /// the Flow tab's connector, so Settings names them and links there.
    pub on_flow: Vec<String>,
    /// `human.in_loop` is `on` (`settings::human_in_loop`), set by `read_at` (the Settings switches read)
    /// and left false by `holds_of`, the pure file read.
    pub human_in_loop: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeRow {
    #[serde(rename = "name")]
    pub mode: String,
    pub level: String,
}

/// `machine-mode --json`, worded.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mode {
    #[serde(skip_deserializing)]
    pub error: Option<Shown>,
    pub mode: String,
    pub level: String,
    /// `hand` or `clock`: who set the mode in force.
    pub by: String,
    pub part: String,
    pub window: String,
    /// The mode the clock runs in this part.
    pub clock_mode: String,
    /// The id of the hand switch `machine-mode undo` can still take back, empty when none can.
    #[serde(default)]
    pub undo_at: String,
    pub modes: Vec<ModeRow>,
    /// The mode in force is not the one the clock wants: a hand switch, which `auto` gives back.
    #[serde(skip_deserializing)]
    pub off_clock: bool,
}

/// One Sentinel watch.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct WatchRow {
    #[serde(rename = "name")]
    pub watch: String,
    /// `TRIP`, `OK`, `ERROR`, or `new`; the state a paused watch froze at.
    pub state: String,
    pub level: Level,
    pub severity: String,
    pub system: String,
    pub what: Shown,
    pub paused: bool,
    /// The quarantine in force on the watch, if one is.
    pub quarantine: Option<Quarantine>,
    /// Whether a quarantine can be taken now: the watch reads red and is not paused.
    pub can_quarantine: bool,
}

/// A red its owner has taken on: `<quarantine>/<name>.quarantine`, one line `UNTIL OWNER AT WHY` that
/// `watch-companion-loop quarantine` writes, in force while UNTIL (epoch) is ahead.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Quarantine {
    pub until: String,
    pub owner: String,
    pub why: Shown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Watches {
    pub error: Option<Shown>,
    /// Red watches first, then the rest by name, the paused last.
    pub rows: Vec<WatchRow>,
    /// Watches that read TRIP or ERROR, whatever their severity.
    pub tripped: usize,
    /// Of those, the red ones: an urgent trip (`Watch::level_of`, `alerts::sev_hue`) with no
    /// quarantine in force, the only count that turns the Watches head red.
    pub red: usize,
    pub paused: usize,
    pub quarantined: usize,
    /// What a quarantine lasts, in hours, for the picker.
    pub hours: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Live {
    /// The holds in force but the stages' (`Holds::on_flow`).
    pub holds: Holds,
    pub mode: Mode,
    pub watches: Watches,
}

fn holds_of(paths: &Paths, now: i64) -> Holds {
    let rows = match holds::read(&paths.holds) {
        Ok(h) => h,
        Err(error) => {
            return Holds {
                error: Some(Shown::note(&error)),
                hours: HOLD_HOURS.to_vec(),
                ..Holds::default()
            }
        }
    };
    let rows: Vec<HoldRow> = rows
        .iter()
        .filter(|h| !h.over(now))
        .map(|h: &Hold| HoldRow {
            resource: h.resource.clone(),
            kind: h.kind.clone(),
            by: h.by.clone(),
            since: h.since.map_or("-".into(), at),
            until: h.until.map_or("-".into(), at),
            reason: h.reason.clone(),
            can_release: h.kind != "claim",
            level: if h.standing(now) { "warn" } else { "ok" },
            since_at: h.since,
            until_at: h.until,
        })
        .collect();
    Holds {
        rows,
        hours: HOLD_HOURS.to_vec(),
        ..Holds::default()
    }
}

fn mode_of(runner: &dyn Runner) -> Mode {
    let err = |error: String| Mode {
        error: Some(Shown::note(&error)),
        ..Mode::default()
    };
    let out = match runner.run(&argv_of(&["machine-mode", "--json"])) {
        Ok(o) => o,
        Err(e) => return err(e),
    };
    match serde_json::from_str::<Mode>(out.trim()) {
        Ok(mut m) if !m.mode.is_empty() => {
            m.off_clock = !m.clock_mode.is_empty() && m.mode != m.clock_mode;
            m
        }
        Ok(_) => err("machine-mode --json named no mode".into()),
        Err(e) => err(format!("machine-mode --json: {e}")),
    }
}

/// The names of `<dir>/*<ext>` with `ext` taken off, sorted.
fn names(dir: &Path, ext: &str) -> Result<Vec<String>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out: Vec<String> = rd
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(ext)?.to_string()))
        .collect();
    out.sort();
    Ok(out)
}

/// The quarantine on `name` still in force at `now`, or none: a missing or empty file is none (the
/// loop empties it when the quarantine ends), a past UNTIL is none, and a file that does not parse is
/// none too, so the watch reads as the loop reads it (fleet-bench's `watch::quarantine_open`).
fn quarantine_of(paths: &Paths, name: &str, now: i64) -> Option<Quarantine> {
    let text = std::fs::read_to_string(paths.quarantine.join(format!("{name}.quarantine"))).ok()?;
    let mut f = text.lines().next()?.splitn(4, ' ');
    let until: i64 = f.next()?.parse().ok()?;
    let owner = f.next()?.to_string();
    let _at = f.next()?;
    let why = f.next().unwrap_or("").trim();
    (until > now).then(|| Quarantine {
        until: at(until),
        owner,
        why: Shown::note(why),
    })
}

fn unread_watches(error: String) -> Watches {
    Watches {
        error: Some(Shown::note(&error)),
        hours: QUARANTINE_HOURS.to_vec(),
        ..Watches::default()
    }
}

/// The rows of the paused watches: their files are the only record, so the state is the one frozen at the pause.
fn paused_rows(paths: &Paths, paused: Vec<String>) -> Vec<WatchRow> {
    let frozen = |n: &str| {
        std::fs::read_to_string(paths.state.join(format!("{n}.state")))
            .map(|s| s.trim().to_string())
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "new".into())
    };
    paused
        .into_iter()
        .map(|name| {
            let yaml = std::fs::read_to_string(paths.watches.join(format!("{name}.yaml.paused")))
                .unwrap_or_default();
            WatchRow {
                state: frozen(&name),
                level: Level::Neutral,
                severity: crate::fleet::runner::field(&yaml, "severity"),
                system: crate::fleet::runner::field(&yaml, "system"),
                what: Shown::note(&crate::fleet::runner::field(&yaml, "what")),
                watch: name,
                paused: true,
                quarantine: None,
                can_quarantine: false,
            }
        })
        .collect()
}

fn watches_of(paths: &Paths, now: i64) -> Watches {
    let live = match crate::fleet::runner::watches(&paths.watches, &paths.state) {
        Ok(w) => w,
        Err(error) => return unread_watches(error),
    };
    let paused = match names(&paths.watches, ".yaml.paused") {
        Ok(n) => n,
        Err(error) => return unread_watches(error),
    };
    let tripped = live
        .iter()
        .filter(|w| matches!(w.state.as_str(), "TRIP" | "ERROR"))
        .count();
    let n_paused = paused.len();
    let mut rows: Vec<WatchRow> = live
        .into_iter()
        .map(|w| WatchRow {
            quarantine: quarantine_of(paths, &w.watch, now),
            can_quarantine: matches!(w.state.as_str(), "TRIP" | "ERROR"),
            watch: w.watch,
            state: w.state,
            level: w.level,
            severity: w.severity,
            system: w.system,
            what: w.what,
            paused: false,
        })
        .collect();
    rows.extend(paused_rows(paths, paused));
    Watches {
        error: None,
        quarantined: rows.iter().filter(|r| r.quarantine.is_some()).count(),
        red: rows
            .iter()
            .filter(|r| r.level == Level::Bad && r.quarantine.is_none())
            .count(),
        rows,
        tripped,
        paused: n_paused,
        hours: QUARANTINE_HOURS.to_vec(),
    }
}

/// Read every switch: each section is its own store, so a failure is that section's error. A stage's
/// hold moves from the list to `on_flow`; with no registry to say which holds are stages, every hold
/// stays listed (Flow says the registry is unreadable).
pub fn read_at(runner: &dyn Runner, paths: &Paths, now: i64) -> Live {
    let mut holds = holds_of(paths, now);
    if let Ok(reg) = agent_core::stages::read_at(&paths.stages) {
        let (flow, rest): (Vec<HoldRow>, Vec<HoldRow>) = std::mem::take(&mut holds.rows)
            .into_iter()
            .partition(|r| reg.arrows.iter().any(|a| a.hold == r.resource));
        holds.on_flow = flow.into_iter().map(|r| r.resource).collect();
        holds.rows = rest;
    }
    holds.human_in_loop = crate::settings::human_in_loop(runner);
    Live {
        holds,
        mode: mode_of(runner),
        watches: watches_of(paths, now),
    }
}

pub fn read(runner: &dyn Runner) -> Live {
    read_at(runner, &Paths::from_env(), chrono::Utc::now().timestamp())
}

fn reason_of(raw: &str) -> Result<String, String> {
    let r = agent_core::lines::one_line(raw);
    if r.chars().count() > REASON_MAX {
        return Err(format!("the reason is at most {REASON_MAX} characters"));
    }
    Ok(if r.is_empty() {
        DEFAULT_REASON.into()
    } else {
        r
    })
}

/// A request to hold a resource for a span, or until the human releases it (`hours` None).
#[derive(Clone, Debug, Default)]
pub struct HoldReq {
    pub resource: String,
    pub hours: Option<u32>,
    /// The reason as typed, checked by `reason_of` before it reaches the argv.
    pub reason_text: String,
    /// The `<repo>[:<path>]` the hold locks for every project's work (`--scope`), or none.
    pub scope: String,
}

/// `agent-hold set <resource> --by human --until @<epoch>|released [--scope <repo>] <reason>`: the human's
/// hold ends on its own within a day, or stands until they release it, the two ends `agent-hold` takes of
/// one set by the human (agent-web is no agent session, so it needs no quote).
pub fn hold_argv(req: &HoldReq, now: i64) -> Result<Vec<String>, String> {
    if !crate::session_actions::is_word(&req.resource) {
        return Err(format!("{:?} is not a resource name", req.resource));
    }
    let until = match req.hours {
        None => UNTIL_RELEASED.to_string(),
        Some(h) if HOLD_HOURS.contains(&h) => format!("@{}", now + i64::from(h) * 3600),
        Some(_) => {
            return Err(format!(
                "a hold lasts {} hours, or until released",
                HOLD_HOURS.map(|h| h.to_string()).join(", ")
            ))
        }
    };
    let reason = reason_of(&req.reason_text)?;
    let mut a = argv_of(&[
        "agent-hold",
        "set",
        &req.resource,
        "--by",
        "human",
        "--kind",
    ]);
    a.extend(["resource".into(), "--until".into(), until]);
    if !req.scope.is_empty() {
        if !crate::session_actions::is_word(&req.scope) {
            return Err(format!("{:?} is not a repo name", req.scope));
        }
        a.extend(["--scope".into(), req.scope.clone()]);
    }
    a.extend(["--".into(), reason]);
    Ok(a)
}

/// A request to release a hold.
#[derive(Clone, Debug, Default)]
pub struct ReleaseReq {
    pub resource: String,
}

/// `agent-hold release R --by human` for a hold in force that is not a claim: the page is the human,
/// so it ends a hold the human set too, which `agent-hold` refuses to anyone else.
pub fn release_argv(h: &Holds, req: &ReleaseReq) -> Result<Vec<String>, String> {
    let row = h
        .rows
        .iter()
        .find(|r| r.resource == req.resource)
        .ok_or_else(|| format!("{} is not held", req.resource))?;
    if !row.can_release {
        return Err(format!(
            "{} is a claim: only the session that holds it releases it",
            req.resource
        ));
    }
    Ok(argv_of(&[
        "agent-hold",
        "release",
        &req.resource,
        "--by",
        "human",
    ]))
}

/// A request to switch the machine mode; `auto` gives it back to the clock and `undo` puts back the
/// state before the last hand switch (`machine-mode` refuses it once the mode has moved since).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeReq {
    pub mode: String,
    /// With `undo`: the switch the Undo was shown for (`Mode::undo_at`), so a newer one is not taken back.
    #[serde(default)]
    pub at: String,
}

/// The verbs `machine-mode` reads before a mode name, which a mode may not be called.
const MODE_VERBS: [&str; 6] = ["auto", "next", "hours", "clock", "undo", "--json"];

/// `machine-mode <mode>` for a mode its modes file lists, or `machine-mode auto` or `undo`.
pub fn mode_argv(m: &Mode, req: &ModeReq) -> Result<Vec<String>, String> {
    if req.mode == "auto" {
        return Ok(argv_of(&["machine-mode", "auto"]));
    }
    if req.mode == "undo" {
        if req.at.is_empty() || !req.at.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("no switch '{}' to undo", req.at));
        }
        return Ok(argv_of(&["machine-mode", "undo", &req.at]));
    }
    if MODE_VERBS.contains(&req.mode.as_str()) || !m.modes.iter().any(|r| r.mode == req.mode) {
        return Err(format!(
            "no mode '{}' (modes: {})",
            req.mode,
            m.modes
                .iter()
                .map(|r| r.mode.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(argv_of(&["machine-mode", &req.mode]))
}

/// A request to pause or resume one Sentinel watch.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchReq {
    #[serde(rename = "name")]
    pub watch: String,
    pub paused: bool,
}

/// `watch-companion-loop pause|resume NAME` for a watch that is in the asked state's opposite.
pub fn watch_argv(w: &Watches, req: &WatchReq) -> Result<Vec<String>, String> {
    let row = w
        .rows
        .iter()
        .find(|r| r.watch == req.watch)
        .ok_or_else(|| format!("{} is not a watch", req.watch))?;
    if row.paused == req.paused {
        return Err(format!(
            "{} is already {}",
            req.watch,
            if req.paused { "paused" } else { "watching" }
        ));
    }
    Ok(argv_of(&[
        "watch-companion-loop",
        if req.paused { "pause" } else { "resume" },
        &req.watch,
    ]))
}

/// A request to quarantine a red watch for a span.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuarantineReq {
    #[serde(rename = "name")]
    pub watch: String,
    pub hours: u32,
    /// What the red waits on, as typed; `watch-companion-loop` refuses a quarantine with none.
    #[serde(rename = "why")]
    pub why_text: String,
}

/// A request to end a quarantine early.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnquarantineReq {
    #[serde(rename = "name")]
    pub watch: String,
}

fn watch_named<'a>(w: &'a Watches, name: &str) -> Result<&'a WatchRow, String> {
    w.rows
        .iter()
        .find(|r| r.watch == name)
        .ok_or_else(|| format!("{name} is not a watch"))
}

/// `watch-companion-loop quarantine NAME --owner human --until @<epoch> --why TEXT` for a watch that
/// reads red now and is not paused. The CLI probes the watch once and refuses one that reads OK, an
/// expiry past its cap and a renewal past the cap from the first quarantine; its words come back.
pub fn quarantine_argv(w: &Watches, req: &QuarantineReq, now: i64) -> Result<Vec<String>, String> {
    let row = watch_named(w, &req.watch)?;
    if row.paused {
        return Err(format!("{} is paused: resume it first", req.watch));
    }
    if !row.can_quarantine {
        return Err(format!(
            "{} reads {}, not red: nothing to quarantine",
            req.watch, row.state
        ));
    }
    if !QUARANTINE_HOURS.contains(&req.hours) {
        return Err(format!(
            "a quarantine lasts {} hours",
            QUARANTINE_HOURS.map(|h| h.to_string()).join(", ")
        ));
    }
    let why = agent_core::lines::one_line(&req.why_text);
    if why.is_empty() {
        return Err("say what the red waits on".into());
    }
    if why.chars().count() > REASON_MAX {
        return Err(format!("the reason is at most {REASON_MAX} characters"));
    }
    let until = format!("@{}", now + i64::from(req.hours) * 3600);
    let mut a = argv_of(&["watch-companion-loop", "quarantine", &req.watch]);
    a.extend(
        [
            "--owner",
            QUARANTINE_OWNER,
            "--until",
            until.as_str(),
            "--why",
            why.as_str(),
        ]
        .map(String::from),
    );
    Ok(a)
}

/// `watch-companion-loop unquarantine NAME` for a watch with a quarantine in force.
pub fn unquarantine_argv(w: &Watches, req: &UnquarantineReq) -> Result<Vec<String>, String> {
    let row = watch_named(w, &req.watch)?;
    if row.quarantine.is_none() {
        return Err(format!("{} is not quarantined", req.watch));
    }
    Ok(argv_of(&[
        "watch-companion-loop",
        "unquarantine",
        &req.watch,
    ]))
}

/// The holds in force now (`action_table`'s `hold-release` checks its target against them).
pub fn holds_now() -> Holds {
    holds_of(&Paths::from_env(), chrono::Utc::now().timestamp())
}

pub fn mode(runner: &dyn Runner, req: &ModeReq) -> Result<String, String> {
    let m = mode_of(runner);
    if let Some(e) = m.error {
        return Err(e.full().to_string());
    }
    runner.run(&mode_argv(&m, req)?)
}

pub fn watch(runner: &dyn Runner, req: &WatchReq) -> Result<String, String> {
    let w = watches_now()?;
    runner.run(&watch_argv(&w, req)?)
}

fn watches_now() -> Result<Watches, String> {
    let w = watches_of(&Paths::from_env(), chrono::Utc::now().timestamp());
    match &w.error {
        Some(e) => Err(e.full().to_string()),
        None => Ok(w),
    }
}

/// Park a red watch under its owner for a span.
pub fn quarantine(runner: &dyn Runner, req: &QuarantineReq) -> Result<String, String> {
    let w = watches_now()?;
    runner.run(&quarantine_argv(&w, req, chrono::Utc::now().timestamp())?)
}

/// End a quarantine early.
pub fn unquarantine(runner: &dyn Runner, req: &UnquarantineReq) -> Result<String, String> {
    let w = watches_now()?;
    runner.run(&unquarantine_argv(&w, req)?)
}

#[cfg(test)]
mod tests;
