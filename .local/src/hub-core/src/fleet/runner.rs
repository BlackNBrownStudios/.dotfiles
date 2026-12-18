//! One runner's page: `#sessions/runners/<name>` on the web, Enter on a Runners row in the TUI. Read only
//! when it is opened (dashboards.md rule 10), and by this one reader for both surfaces (rule 8).
//! Nothing is kept; each part reads the file its writer owns:
//!
//! | part     | source                                                                             |
//! |----------|------------------------------------------------------------------------------------|
//! | conf     | `<agents>/<name>.conf`, every `KEY=value` in file order, secrets masked             |
//! | registry | as the Workers row's: its role file, the 24h calls, judge-eval's rule table          |
//! | runs     | agentctl's `runs.jsonl` for `RUN_DAYS`, each with its log's byte ranges, and the `<name>/run` sidecar while one runs |
//! | status   | agentctl's `<name>/status` (with `next=`, the runner's own next try) and the tail of `<INBOX>/activity.log` |
//! | calls    | agentctl-run's `calls.jsonl`: totals for 24h and 7d, and the newest `PAGE_CALLS`     |
//! | extras   | one block the conf's `DETAIL=` key names (`DETAILS`): content is data              |
//! | instructions | `judge-eval prompts <name>` for a lane (a conf with `SCORE=` or `PROMPT=`): what it is told and held to |
//!
//! A runner with no run in the window is an empty `runs`, not an error; an unknown name is.

use super::*;
use crate::display::{Notes, Shown};
use crate::outbox::Step;

/// How far back the runs go.
pub const RUN_DAYS: i64 = 14;
const PAGE_RUNS: usize = 20;
const PAGE_ACTIVITY: usize = 20;
const PAGE_CALLS: usize = 20;
/// The newest verdicts and steps an extras block lists; the Log tab keeps the whole lists.
pub const PAGE_ROWS: usize = 10;
/// Enough of calls.jsonl for a week at today's rate (about 70 KB a day); `partial` says when not.
const CALLS_WEEK_TAIL: u64 = 16 << 20;
const INGEST_TAIL: u64 = 2 << 20;

/// The extras blocks a conf's `DETAIL=` can name.
pub const DETAILS: [&str; 4] = [
    "dispatch-verdicts",
    "ask-judge",
    "ingest",
    "sentinel-watches",
];

/// The intake steps the ingest block counts: what inbox-triage does with a line.
const INTAKE: [&str; 7] = [
    "moved", "filed", "dup", "planned", "left", "asked", "refused",
];

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Runner {
    pub at: i64,
    #[serde(rename = "name")]
    pub runner: String,
    /// `<part>: <why>` for each part that could not be read; the rest still show.
    pub errors: Vec<Shown>,
    pub lane: String,
    pub description: Shown,
    pub enabled: bool,
    /// running, idle or off, the Workers row's words.
    pub state: String,
    pub running_since: Option<i64>,
    /// Its timer's next start, else the `next=` it wrote in its status.
    pub next: Option<i64>,
    pub registry: Registry,
    pub conf: Vec<ConfLine>,
    /// agentctl's status contract as written: state, project, item, detail, next, updated.
    pub status: BTreeMap<String, String>,
    /// activity.log, newest first.
    pub activity: Vec<Outcome>,
    /// Newest first, a running one at the top; at most `PAGE_RUNS`, the counts cover them all.
    pub runs: Vec<Job>,
    pub runs_total: u32,
    /// Finished runs in the window past the `runs` shown.
    pub runs_older: u32,
    pub failed_total: u32,
    /// One bucket per local day, oldest first, ending today.
    pub days: Vec<Day>,
    pub calls: PageCalls,
    pub extras: Extras,
    /// For a lane, `judge-eval prompts <name>` as printed: its prompt files, schema and gates.
    /// Empty for any other runner; a lane whose text cannot be read has an `instructions:` error.
    /// Many lines of markdown, shown as a block.
    #[serde(rename = "instructions")]
    pub prompt_md: String,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct ConfLine {
    pub key: String,
    #[serde(rename = "value")]
    pub setting: String,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Day {
    /// `MM-DD`, local.
    pub day: String,
    pub runs: u32,
    pub failed: u32,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct PageCalls {
    pub day: Totals,
    pub week: Totals,
    /// The tail read starts inside the week, so `week` is a floor.
    pub partial: bool,
    /// Newest first.
    pub recent: Vec<Call>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Totals {
    pub calls: u32,
    pub errors: u32,
    pub tokens: u64,
    /// None with no call that reported one.
    pub cost: Option<f64>,
    pub p50_ms: Option<u64>,
}

/// One Sentinel watch as its state files say.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Watch {
    #[serde(rename = "name")]
    pub watch: String,
    /// TRIP, OK, ERROR, or `new` before its first run.
    pub state: String,
    /// The hue of `state`, judged here for both surfaces: tripped or failing red, ok green, new grey.
    pub level: crate::vocab::Level,
    pub severity: String,
    /// Its `project:`, a canonical project name; empty for a fleet-wide watch.
    pub project: String,
    /// Its `system:`, the area it watches (an epic's system); empty for a watch that names none.
    pub system: String,
    pub since: Option<i64>,
    pub lastrun: Option<i64>,
    pub lasttrip: Option<i64>,
    /// What it looks at: the text of its `where:`.
    pub place: Shown,
    /// What it checks: its `what:`.
    pub what: crate::display::Shown,
    /// What to do when it trips: its `action:`.
    pub action: Shown,
    /// Its last probe output (`<state>/<name>.out`, kept only while it is red), the first
    /// `EVIDENCE_LINES` lines.
    #[serde(rename = "evidence")]
    pub probe_output: String,
    /// Paused (`<name>.yaml.paused`, `watch-companion-loop pause`): its state is the one frozen at
    /// the pause and its hue grey. Only `every_watch` lists the paused.
    pub paused: bool,
    /// The quarantine in force on it; only `every_watch` reads them.
    pub quarantine: Option<Quarantine>,
}

/// A red its owner has taken on: `<quarantine>/<name>.quarantine`, one line `UNTIL OWNER AT WHY` that
/// `watch-companion-loop quarantine` writes, in force while UNTIL (epoch) is ahead.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Quarantine {
    pub until: String,
    pub owner: String,
    pub why: Shown,
}

/// The longest a watch's reason runs on one hover or table cell, in characters.
pub const REASON_CHARS: usize = 140;

impl Watch {
    /// A quarantine can be taken on it now: it reads red (TRIP or ERROR) and is not paused.
    pub fn can_quarantine(&self) -> bool {
        !self.paused && matches!(self.state.as_str(), "TRIP" | "ERROR")
    }

    /// The hue of a watch: `TRIP` red only at a red severity (`alerts::sev_hue`, urgent), else
    /// amber; `ERROR` (it could not check) amber; `OK` green; anything else (`new`) grey.
    pub fn level_of(state: &str, severity: &str) -> crate::vocab::Level {
        use crate::vocab::Level;
        match state {
            "TRIP" if crate::alerts::sev_hue(severity) == crate::home::Level::Red => Level::Bad,
            "TRIP" | "ERROR" => Level::Warn,
            "OK" => Level::Ok,
            _ => Level::Neutral,
        }
    }

    /// Why it is red, in one line: the first line of its last probe output after the runner's own
    /// status header (`TRIP exit 1 (want 0)`), cut to `REASON_CHARS`. Empty when the probe said
    /// nothing past the header, so a surface can say "no reason recorded".
    pub fn reason(&self) -> String {
        let mut lines = self.probe_output.lines();
        let first = lines.next().unwrap_or_default();
        let header = ["TRIP exit ", "ERROR exit ", "OK exit "]
            .iter()
            .any(|h| first.starts_with(h));
        let mut rest = lines.map(str::trim);
        let line = if header {
            rest.find(|l| !l.is_empty())
        } else {
            Some(first.trim())
                .filter(|l| !l.is_empty())
                .or_else(|| rest.find(|l| !l.is_empty()))
        };
        let line = line.unwrap_or_default();
        match line.char_indices().nth(REASON_CHARS) {
            Some((i, _)) => format!("{}...", line[..i].trim_end()),
            None => line.to_string(),
        }
    }
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Extras {
    #[default]
    None,
    /// the dispatch judge (dispatch-judge.conf): the verdict counts and the newest `PAGE_ROWS`.
    DispatchVerdicts { dispatch: Box<Dispatch> },
    /// The answer judge's tiles and every verdict: a surface cuts them to its view and its
    /// own cap (`Judge::view`; the TUI's `PAGE_ROWS`, agent-web's `RUNNER_ROWS`), so its state tiles count them all.
    AskJudge { judge: Box<Judge> },
    /// The intake steps in the chain event log for the week: counts and the newest `PAGE_ROWS`.
    Ingest {
        counts_7d: BTreeMap<String, u32>,
        steps: Vec<Step>,
        partial: bool,
    },
    /// Every Sentinel watch, TRIP and ERROR first, and how many trip (`tripped`, the Alerts
    /// card's Watches tripped figure), so the page prints the count rather than making it.
    SentinelWatches { watches: Vec<Watch>, tripped: usize },
}

impl Extras {
    pub fn sentinel(watches: Vec<Watch>) -> Extras {
        Extras::SentinelWatches {
            tripped: tripped(&watches),
            watches,
        }
    }
}

/// The watches whose state file says TRIP: the one count of tripped watches.
pub fn tripped(watches: &[Watch]) -> usize {
    watches.iter().filter(|w| w.state == "TRIP").count()
}

/// The page for `name`, timers read from systemd.
pub fn read(paths: &Paths, name: &str) -> Result<Runner, String> {
    read_with(paths, name, &|| super::judge_eval(paths))
}

/// As `read`, with judge-eval's answer from `judge_eval`, asked only for a judge's page.
pub fn read_with(
    paths: &Paths,
    name: &str,
    judge_eval: &dyn Fn() -> Result<String, String>,
) -> Result<Runner, String> {
    let mut errors = vec![];
    let timers = jobs::timer_starts().unwrap_or_else(|e| {
        errors.note(format!("timers: {e}"));
        HashMap::new()
    });
    let mut r = runner_with(paths, name, jobs::now(), &timers, judge_eval)?;
    errors.append(&mut r.errors);
    r.errors = errors;
    Ok(r)
}

/// A runner's name as agentctl takes it; anything else never reaches a path.
fn valid(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The page for `name` at `at`, with the timer starts given. Err for a name with no conf.
pub fn runner(
    paths: &Paths,
    name: &str,
    at: i64,
    timers: &HashMap<String, i64>,
) -> Result<Runner, String> {
    runner_with(paths, name, at, timers, &|| super::judge_eval(paths))
}

/// The dispatch judge's extras: its counts and the newest `PAGE_ROWS` verdicts.
fn dispatch_extras(paths: &Paths, at: i64, errors: &mut Vec<String>) -> Extras {
    let mut dispatch = read_dispatch(paths, at, errors);
    dispatch.recent.truncate(PAGE_ROWS);
    Extras::DispatchVerdicts {
        dispatch: Box::new(dispatch),
    }
}

fn runner_with(
    paths: &Paths,
    name: &str,
    at: i64,
    timers: &HashMap<String, i64>,
    judge_eval: &dyn Fn() -> Result<String, String>,
) -> Result<Runner, String> {
    if !valid(name) {
        return Err(format!("{name:?} is not a runner name"));
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let path = paths.agents.join(format!("{name}.conf"));
    let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("no runner named {name}"),
        _ => format!("{}: {e}", path.display()),
    })?;
    let state = &paths.jobs.agentctl;
    let c = parse_conf(name, &text, &home, state);
    let keys = kv(&text, &["SENTINEL_WATCHES", "SENTINEL_STATE"], &home);
    let key = |k: &str| keys.get(k).cloned().unwrap_or_default();
    let detail = c.extras_block.clone();
    let mut errors = vec![];

    let (runs, runs_total, runs_older, failed_total, days, running_since) =
        runs(paths, name, at, &mut errors);

    let status = read_status(state, name);
    let activity = match tail(&c.inbox.join("activity.log"), ACTIVITY_TAIL) {
        Ok((t, _)) => t
            .lines()
            .rev()
            .filter_map(parse_activity)
            .take(PAGE_ACTIVITY)
            .collect(),
        Err(e) => {
            errors.push(format!("activity: {e}"));
            vec![]
        }
    };

    let lf = langfuse_sessions(&paths.agents.join("nightly-measure.conf"));
    let (calls_text, cut) = tail(&paths.calls, CALLS_WEEK_TAIL).unwrap_or_else(|e| {
        errors.push(format!("calls: {e}"));
        Default::default()
    });
    // The file is in write order, so its first line is the tail's oldest. Only this runner's
    // lines are parsed: a name is `valid`, so its line carries it unescaped.
    let oldest = calls_text
        .lines()
        .find_map(|l| parse_call(l, &lf))
        .map(|(_, c, _)| c.at);
    let mine: Vec<(String, Call, String)> = calls_text
        .lines()
        .filter(|l| l.contains(name))
        .filter_map(|l| parse_call(l, &lf))
        .filter(|(agent, _, _)| agent == name)
        .collect();
    let page_calls = page_calls(&mine, cut, oldest, at);

    // judge-eval is the slow part: only a judge's page asks it.
    let (judge, evals) = if !c.score.is_empty() || detail == "ask-judge" {
        match judge_eval().and_then(|t| judges(&t)) {
            Ok((j, e, _)) => (j, e),
            Err(e) => {
                errors.push(format!("judges: {e}"));
                Default::default()
            }
        }
    } else {
        Default::default()
    };
    let roles = read_roles(&paths.roles, std::slice::from_ref(&c));
    let registry = registry(&c, &roles, &calls_of(mine, at), &evals);

    let extras = match detail.as_str() {
        "" => Extras::None,
        "dispatch-verdicts" => dispatch_extras(paths, at, &mut errors),
        "ask-judge" => Extras::AskJudge {
            judge: Box::new(judge),
        },
        "ingest" => match tail(&paths.notes_state.join("ingest.jsonl"), INGEST_TAIL) {
            Ok((t, cut)) => ingest(&t, cut, at),
            Err(e) => {
                errors.push(format!("ingest: {e}"));
                Extras::None
            }
        },
        "sentinel-watches" => {
            let (dir, state) = watch_dirs(&home, key);
            match watches(&dir, &state) {
                Ok(watches) => Extras::sentinel(watches),
                Err(e) => {
                    errors.push(format!("sentinel: {e}"));
                    Extras::None
                }
            }
        }
        other => {
            errors.push(format!(
                "DETAIL={other}: not a known extras block ({})",
                DETAILS.join(", ")
            ));
            Extras::None
        }
    };

    let (prompt_md, e) = instructions(paths, &c);
    errors.extend(e);
    let next = timers
        .get(&format!("{AGENTCTL_PREFIX}{name}.service"))
        .copied()
        .filter(|&n| n > 0)
        .or_else(|| own_next(&status));
    Ok(Runner {
        at,
        runner: name.to_string(),
        errors: Shown::notes(errors),
        state: match (running_since, c.enabled) {
            (Some(_), _) => "running",
            (None, true) => "idle",
            (None, false) => "off",
        }
        .into(),
        lane: c.lane,
        description: c.description,
        enabled: c.enabled,
        running_since,
        next,
        registry,
        conf: assignments(&text, &home)
            .into_iter()
            .map(|(key, value)| ConfLine {
                setting: if secret(&key) { "(set)".into() } else { value },
                key,
            })
            .collect(),
        status,
        activity,
        runs,
        runs_total,
        runs_older,
        failed_total,
        days,
        calls: page_calls,
        extras,
        prompt_md,
    })
}

/// A lane's `judge-eval prompts` text (`Conf::instructed`) and each problem as an `instructions:`
/// error; nothing for any other runner.
fn instructions(paths: &Paths, c: &Conf) -> (String, Vec<String>) {
    if !c.instructed() {
        return Default::default();
    }
    let (text, e) = super::judge_prompts(paths, &c.runner);
    (
        masked(&text),
        e.into_iter()
            .map(|e| format!("instructions: {e}"))
            .collect(),
    )
}

/// The text with each `KEY=value` line whose key is a `secret` masked, as the conf table masks it:
/// judge-eval prints a caller conf's gate lines as they are.
fn masked(text: &str) -> String {
    text.lines()
        .map(|l| match l.split_once('=') {
            Some((k, _)) if is_key(k) && secret(k) => format!("{k}=(set)\n"),
            _ => format!("{l}\n"),
        })
        .collect()
}

/// A shell variable name in agentctl's conf style: upper case, digits and underscores.
fn is_key(k: &str) -> bool {
    k.starts_with(|c: char| c.is_ascii_uppercase())
        && k.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A conf key whose value the page must not show.
fn secret(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    k.contains("SECRET")
        || k.contains("PASSWORD")
        || k == "TOKEN"
        || k.ends_with("_TOKEN")
        || k.ends_with("_KEY")
}

type Runs = (Vec<Job>, u32, u32, u32, Vec<Day>, Option<i64>);

/// The runner's ledger runs in the window, a running one from its sidecar first, newest first.
fn runs(paths: &Paths, name: &str, at: i64, errors: &mut Vec<String>) -> Runs {
    let ledger = paths.jobs.agentctl.join("runs.jsonl");
    let mut mine: Vec<Job> = match jobs::read_or_empty(&ledger) {
        Ok(t) => {
            let (all, bad) = jobs::parse_agentctl_ledger(&t, at - RUN_DAYS * DAY);
            if bad > 0 {
                errors.push(format!(
                    "runs: {bad} unreadable line(s) in {} skipped",
                    ledger.display()
                ));
            }
            all.into_iter().filter(|j| j.job == name).collect()
        }
        Err(e) => {
            errors.push(format!("runs: {e}"));
            vec![]
        }
    };
    mine.sort_by_key(|j| std::cmp::Reverse(j.finished));
    let today = local_day(at);
    let mut days: Vec<Day> = (0..RUN_DAYS)
        .rev()
        .filter_map(|i| today.map(|d| d - chrono::Days::new(i as u64)))
        .map(|d| Day {
            day: d.format("%m-%d").to_string(),
            ..Default::default()
        })
        .collect();
    let (mut total, mut failed) = (0, 0);
    for j in &mine {
        total += 1;
        failed += u32::from(j.ok == Some(false));
        let Some(d) = j.finished.and_then(local_day) else {
            continue;
        };
        let key = d.format("%m-%d").to_string();
        if let Some(b) = days.iter_mut().find(|b| b.day == key) {
            b.runs += 1;
            b.failed += u32::from(j.ok == Some(false));
        }
    }
    mine.truncate(PAGE_RUNS);
    let older = total - mine.len() as u32;
    let running = running(&paths.jobs.agentctl, name, at);
    let since = running.as_ref().and_then(|j| j.started);
    mine.splice(0..0, running);
    (mine, total, older, failed, days, since)
}

fn local_day(t: i64) -> Option<chrono::NaiveDate> {
    Local.timestamp_opt(t, 0).single().map(|d| d.date_naive())
}

/// The run in flight, from the `run` sidecar agentctl writes at a start and removes at the stop:
/// `<started> <invocation> <stdout offset> <stderr offset>`.
fn running(state: &Path, name: &str, at: i64) -> Option<Job> {
    let s = std::fs::read_to_string(state.join(name).join("run")).ok()?;
    let f: Vec<&str> = s.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let started = f.first().and_then(|v| v.parse::<i64>().ok())?;
    let mut j = Job::new(jobs::Source::Agentctl, name, State::Running);
    j.started = Some(started);
    j.secs = Some(at - started);
    j.result = "running".into();
    j.log = Some(jobs::LogRef::Runner {
        name: name.to_string(),
        out: (n(2), None),
        err: (n(3), None),
    });
    if let Some(inv) = f.get(1).filter(|v| **v != "-") {
        j.detail = Shown::note(&format!("inv {}", &inv[..inv.len().min(8)]));
    }
    Some(j)
}

/// agentctl's status contract for a runner; a runner that never reported has none.
pub fn read_status(state: &Path, name: &str) -> BTreeMap<String, String> {
    std::fs::read_to_string(state.join(name).join("status"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The `next=` a runner wrote in its status: its own next try, for one no timer starts.
pub fn status_next(state: &Path, name: &str) -> Option<i64> {
    own_next(&read_status(state, name))
}

fn own_next(status: &BTreeMap<String, String>) -> Option<i64> {
    status
        .get("next")
        .and_then(|v| v.parse().ok())
        .filter(|&n: &i64| n > 0)
}

/// The runner's calls (its parsed calls.jsonl lines, in file order): totals for the day and the
/// week before `at`, the newest `PAGE_CALLS`. `oldest` is the tail's first call; a `cut` tail
/// that starts inside the week makes the week a floor.
fn page_calls(
    mine: &[(String, Call, String)],
    cut: bool,
    oldest: Option<i64>,
    at: i64,
) -> PageCalls {
    let within = |since: i64| -> Totals {
        let cs: Vec<&Call> = mine
            .iter()
            .map(|(_, c, _)| c)
            .filter(|c| c.at >= since)
            .collect();
        let mut ms: Vec<u64> = cs.iter().map(|c| c.ms).collect();
        ms.sort_unstable();
        Totals {
            calls: cs.len() as u32,
            errors: cs.iter().filter(|c| !c.ok).count() as u32,
            tokens: cs.iter().map(|c| c.tokens).sum(),
            cost: cs
                .iter()
                .filter_map(|c| c.cost)
                .fold(None, |a, x| Some(a.unwrap_or(0.0) + x)),
            p50_ms: nearest_rank(&ms, 50),
        }
    };
    PageCalls {
        day: within(at - DAY),
        week: within(at - WEEK),
        partial: cut && oldest.is_some_and(|o| o >= at - WEEK),
        // The file is in write order, so the last lines are the newest.
        recent: mine
            .iter()
            .rev()
            .take(PAGE_CALLS)
            .map(|(_, c, _)| c.clone())
            .collect(),
    }
}

/// The intake steps of the week before `at` in the chain event log's tail.
pub fn ingest(text: &str, cut: bool, at: i64) -> Extras {
    let mut counts_7d = BTreeMap::new();
    let mut oldest = i64::MAX;
    let mut steps: Vec<Step> = vec![];
    for s in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Step>(l).ok())
    {
        let Some(t) = ts(&s.ts) else {
            continue;
        };
        oldest = oldest.min(t);
        if t < at - WEEK || !INTAKE.contains(&s.verb.as_str()) {
            continue;
        }
        *counts_7d.entry(s.verb.clone()).or_default() += 1;
        steps.push(s);
    }
    steps.reverse();
    steps.truncate(PAGE_ROWS);
    Extras::Ingest {
        counts_7d,
        steps,
        partial: cut && oldest >= at - WEEK,
    }
}

/// Sentinel's watch and state directories: what `var` says for each, else its place under `home`.
pub fn watch_dirs(home: &str, var: impl Fn(&str) -> String) -> (PathBuf, PathBuf) {
    let dir = |k: &str, d: PathBuf| {
        Some(var(k))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or(d)
    };
    let home = Path::new(home);
    (
        dir(
            "SENTINEL_WATCHES",
            agent_core::store::under(home, "watches"),
        ),
        dir(
            "SENTINEL_STATE",
            agent_core::paths::state_under(home).join("watch-companion"),
        ),
    )
}

/// Where `watch-companion-loop quarantine` keeps each watch's quarantine: what `SENTINEL_QUARANTINE`
/// says, else the store every machine clones, so whichever machine holds the fleet lease reads the one
/// record (sentinel-watch.sh `watch_quarantine_dir`; ar-7628).
pub fn quarantine_dir(home: &str, var: impl Fn(&str) -> String) -> PathBuf {
    Some(var("SENTINEL_QUARANTINE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| agent_core::store::under(Path::new(home), "quarantine"))
}

/// How much of a red watch's probe output a row carries.
pub const EVIDENCE_LINES: usize = 20;

/// The text of a watch file's top-level `key:`, a one-liner or a folded block (`>-`, `|`), on
/// one line.
pub(crate) fn field(yaml: &str, key: &str) -> String {
    let head = format!("{key}:");
    let mut lines = yaml.lines().skip_while(|l| !l.starts_with(&head));
    let Some(first) = lines.next() else {
        return String::new();
    };
    let first = first[head.len()..].trim();
    let first = if matches!(first, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
        ""
    } else {
        first
            .strip_prefix('"')
            .and_then(|f| f.strip_suffix('"'))
            .or_else(|| first.strip_prefix('\'').and_then(|f| f.strip_suffix('\'')))
            .unwrap_or(first)
    };
    let rest = lines
        .take_while(|l| l.starts_with(' ') || l.is_empty())
        .map(str::trim)
        .filter(|l| !l.starts_with('#'));
    std::iter::once(first)
        .chain(rest)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every `<watches>/*.yaml` with its `<state>/<name>.*` files, TRIP and ERROR first, then by name.
pub fn watches(dir: &Path, state: &Path) -> Result<Vec<Watch>, String> {
    let mut out = files(dir, state, ".yaml")?;
    let rank = |w: &Watch| match w.state.as_str() {
        "TRIP" => 0,
        "ERROR" => 1,
        _ => 2,
    };
    out.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.watch.cmp(&b.watch)));
    Ok(out)
}

/// Every watch, as Alerts' Watches lists them: the live ones as `watches` orders them, each with
/// the quarantine in force at `now` in `quarantine` (`quarantine_dir`), then the paused by name.
pub fn every_watch(
    dir: &Path,
    state: &Path,
    quarantine: &Path,
    now: i64,
) -> Result<Vec<Watch>, String> {
    let mut out = watches(dir, state)?;
    for w in &mut out {
        w.quarantine = quarantine_of(quarantine, &w.watch, now);
    }
    let mut paused = files(dir, state, ".yaml.paused")?;
    paused.sort_by(|a, b| a.watch.cmp(&b.watch));
    for w in &mut paused {
        w.paused = true;
        w.level = crate::vocab::Level::Neutral;
    }
    out.extend(paused);
    Ok(out)
}

/// The quarantine on `name` still in force at `now`, or none: a missing or empty file is none (the
/// loop empties it when the quarantine ends), a past UNTIL is none, and a file that does not parse is
/// none too, so the watch reads as the loop reads it (fleet-bench's `watch::quarantine_open`).
fn quarantine_of(dir: &Path, name: &str, now: i64) -> Option<Quarantine> {
    let text = std::fs::read_to_string(dir.join(format!("{name}.quarantine"))).ok()?;
    let mut f = text.lines().next()?.splitn(4, ' ');
    let until: i64 = f.next()?.parse().ok()?;
    let owner = f.next()?.to_string();
    let _at = f.next()?;
    let why = f.next().unwrap_or("").trim();
    (until > now).then(|| Quarantine {
        until: crate::settings::at(until),
        owner,
        why: Shown::note(why),
    })
}

/// Every `<dir>/<name><ext>` watch file with its `<state>/<name>.*` files, unordered.
fn files(dir: &Path, state: &Path, ext: &str) -> Result<Vec<Watch>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let read = |n: &str, ext: &str| {
        std::fs::read_to_string(state.join(format!("{n}.{ext}")))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let out: Vec<Watch> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_str()?.strip_suffix(ext)?.to_string();
            let yaml = std::fs::read_to_string(&p).unwrap_or_default();
            let severity = yaml
                .lines()
                .find_map(|l| l.strip_prefix("severity:"))
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            let st = read(&name, "state");
            let out = read(&name, "out");
            let state = if st.is_empty() { "new".into() } else { st };
            Some(Watch {
                level: Watch::level_of(&state, &severity),
                state,
                severity,
                project: field(&yaml, "project"),
                system: field(&yaml, "system"),
                since: read(&name, "since").parse().ok(),
                lastrun: read(&name, "lastrun").parse().ok(),
                lasttrip: read(&name, "lasttrip").parse().ok(),
                place: Shown::sub(&field(&yaml, "where")),
                what: Shown::note(&field(&yaml, "what")),
                action: Shown::next(&field(&yaml, "action")),
                probe_output: out
                    .lines()
                    .take(EVIDENCE_LINES)
                    .collect::<Vec<_>>()
                    .join("\n"),
                watch: name,
                ..Watch::default()
            })
        })
        .collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_strips_quotes_and_skips_comment_lines() {
        let yaml = "what: \"the nightly\"\naction: 'rerun it'\nwhere: >-\n  GitHub,\n  # not this\n  unity\nsev: high\n";
        assert_eq!(field(yaml, "what"), "the nightly");
        assert_eq!(field(yaml, "action"), "rerun it");
        assert_eq!(field(yaml, "where"), "GitHub, unity");
        assert_eq!(field(yaml, "missing"), "");
    }

    const T: i64 = 1_762_200_000; // 2025-11-03T12:00:00-08:00

    /// Each error line of a runner page, whole.
    fn errors(r: &Runner) -> Vec<&str> {
        r.errors.iter().map(Shown::full).collect()
    }

    /// A throwaway state tree under the system temp dir, removed on drop.
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(tag: &str) -> (Fixture, Paths) {
        let root = std::env::temp_dir().join(format!(
            "hub-core-runner-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let state = root.join("state");
        for d in [
            "agents", "roles", "state", "dispatch", "notes", "watches", "wc",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let paths = Paths {
            agents: root.join("agents"),
            roles: root.join("roles"),
            calls: state.join("calls.jsonl"),
            jobs: jobs::Paths {
                agentctl: state,
                unity_runs: root.join("unity-runs.tsv"),
                test_runs: root.join("test-runs.tsv"),
                test_live: root.join("test-live"),
                cache: root.join("cache"),
                builds: crate::builds::Paths::from_env(),
            },
            dispatch: root.join("dispatch"),
            state: root.join("state.json"),
            // Never run: no fixture conf below is a judge.
            judge_eval: root.join("no-judge-eval").display().to_string(),
            notes_state: root.join("notes"),
            lanes: root.join("lanes.tsv"),
            fleet_cost: root.join("fleet-cost.json"),
        };
        (Fixture(root), paths)
    }

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn iso(t: i64) -> String {
        DateTime::<chrono::Utc>::from_timestamp(t, 0)
            .unwrap()
            .to_rfc3339()
    }

    fn ledger(
        name: &str,
        started: i64,
        secs: i64,
        result: &str,
        outcome: &str,
        out: (u64, u64),
    ) -> String {
        format!(
            r#"{{"name":"{name}","invocation":"abcdef1234","started":{started},"finished":{},"result":"{result}","exit":"0","outcome":"{outcome}","out":[{},{}],"err":[0,0]}}"#,
            started + secs,
            out.0,
            out.1
        )
    }

    #[test]
    fn a_runner_page_reads_its_conf_runs_status_activity_calls_and_extras() {
        let (fx, paths) = fixture("full");
        seed_conf(&paths);
        seed_runs(&paths);
        seed_calls(&paths);
        seed_ingest(&paths);

        let r = runner(&paths, "inbox-triage", T, &HashMap::new()).unwrap();
        assert_page_head(&r, &paths);
        assert_conf(&r);
        assert_runs(&r);
        assert_activity(&r);
        assert_calls(&r);
        assert_extras(&r);
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["extras"]["kind"], "ingest");
        drop(fx);
    }

    /// Writes the `inbox-triage` conf and its role, the conf's INBOX pointed at the state dir.
    fn seed_conf(paths: &Paths) {
        let st = &paths.jobs.agentctl;
        write(
            &paths.agents.join("inbox-triage.conf"),
            "# a comment\nNAME=inbox-triage\nKIND=persistent\nLANE=maintain\nDESCRIPTION='Route the outbox'\nINBOX=\"$HOME/nowhere-used\"\nROLE=distill\nMODEL=claude-opus-5-5\nDETAIL=ingest\nLANGFUSE_SECRET_KEY=sk-123\nAPI_TOKEN=t\n",
        );
        // INBOX is overridden to the state dir so activity.log sits beside status.
        let text = std::fs::read_to_string(paths.agents.join("inbox-triage.conf")).unwrap();
        write(
            &paths.agents.join("inbox-triage.conf"),
            &text.replace(
                "$HOME/nowhere-used",
                &st.join("inbox-triage").display().to_string(),
            ),
        );
        write(
            &paths.roles.join("distill.role"),
            "ROLE_DESC='reads, answers'\nROLE_WRITE=no\n",
        );
    }

    /// Writes the runs ledger, the in-flight marker, the status file and the activity log.
    fn seed_runs(paths: &Paths) {
        let st = &paths.jobs.agentctl;
        write(
            &st.join("runs.jsonl"),
            &[
                ledger(
                    "inbox-triage",
                    T - 20 * DAY,
                    60,
                    "success",
                    "WORKED",
                    (0, 10),
                ),
                ledger(
                    "inbox-triage",
                    T - 3 * DAY,
                    60,
                    "success",
                    "WORKED",
                    (10, 20),
                ),
                ledger("other", T - 2 * DAY, 60, "success", "WORKED", (0, 5)),
                ledger("inbox-triage", T - 3600, 30, "failed", "FAILED", (20, 40)),
                "not json".into(),
            ]
            .join("\n"),
        );
        write(
            &st.join("inbox-triage/run"),
            &format!("{} 5c0da7977c8d4b54 40 7\n", T - 120),
        );
        write(
            &st.join("inbox-triage/status"),
            &format!("state=working\nproject=\nitem=agent-runtime\ndetail=moved 0; retry 12:05\nnext={}\nupdated={}\n", T + 300, T - 10),
        );
        write(
            &st.join("inbox-triage/activity.log"),
            "[2025-11-03T10:00:00-08:00] outcome=NOOP moved 0\n[2025-11-03T11:00:00-08:00] outcome=FAILED model call failed\n",
        );
    }

    /// Writes the calls ledger: three calls of `inbox-triage` and one of another runner.
    fn seed_calls(paths: &Paths) {
        let call = |at: i64, ms: u64, exit: u8, cost: f64| {
            format!(
                r#"{{"agent":"inbox-triage","at":"{}","id":"c{at}","duration_ms":{ms},"exit":{exit},"gen_ai.response.model":"opus","cost_usd":{cost},"gen_ai.usage.input_tokens":10,"gen_ai.usage.output_tokens":5}}"#,
                iso(at)
            )
        };
        write(
            &paths.calls,
            &[
                call(T - 3 * DAY, 4000, 0, 0.5),
                call(T - 2 * 3600, 1000, 0, 0.25),
                call(T - 3600, 3000, 1, 0.25),
                r#"{"agent":"other","at":"2025-11-03T11:30:00-08:00","duration_ms":1,"exit":0}"#
                    .into(),
            ]
            .join("\n"),
        );
    }

    /// Writes the ingest steps: one too old, the intake ones, one that is no intake step.
    fn seed_ingest(paths: &Paths) {
        let step = |at: i64, action: &str, text: &str| {
            format!(
                r#"{{"ts":"{}","action":"{action}","from":"outbox","to":"demo","lane":"","text":"{text}"}}"#,
                iso(at)
            )
        };
        write(
            &paths.notes_state.join("ingest.jsonl"),
            &[
                step(T - 8 * DAY, "filed", "too old"),
                step(T - 2 * DAY, "moved", "one"),
                step(T - DAY, "filed", "one"),
                step(T - 60, "item-set", "not intake"),
                step(T - 30, "left", "two"),
            ]
            .join("\n"),
        );
    }

    /// The page's unreadable-line error, lane, state, timing, status and registry row.
    fn assert_page_head(r: &Runner, paths: &Paths) {
        let st = &paths.jobs.agentctl;
        assert_eq!(
            r.errors,
            vec![Shown::note(&format!(
                "runs: 1 unreadable line(s) in {} skipped",
                st.join("runs.jsonl").display()
            ))]
        );
        assert_eq!((r.lane.as_str(), r.state.as_str()), ("maintain", "running"));
        assert_eq!(r.running_since, Some(T - 120));
        // No timer: the runner's own next try.
        assert_eq!(r.next, Some(T + 300));
        assert_eq!(r.status["detail"], "moved 0; retry 12:05");
        assert_eq!(r.registry.role_desc, "reads, answers");
        assert_eq!(r.registry.model, "claude-opus-5-5");
    }

    /// The conf in file order, secrets masked.
    fn assert_conf(r: &Runner) {
        // The conf in file order, secrets masked.
        let conf: Vec<(&str, &str)> = r
            .conf
            .iter()
            .map(|c| (c.key.as_str(), c.setting.as_str()))
            .collect();
        assert_eq!(conf[0], ("NAME", "inbox-triage"));
        assert!(conf.contains(&("LANGFUSE_SECRET_KEY", "(set)")));
        assert!(conf.contains(&("API_TOKEN", "(set)")));
        assert!(conf.contains(&("DESCRIPTION", "Route the outbox")));
    }

    /// The runs, their log refs, the totals and the day strip.
    fn assert_runs(r: &Runner) {
        // Runs: the one in flight first, then the window's newest first; the 20-day-old one
        // and another runner's are not here.
        let runs: Vec<(&str, Option<i64>)> = r
            .runs
            .iter()
            .map(|j| (j.result.as_str(), j.started))
            .collect();
        assert_eq!(
            runs,
            vec![
                ("running", Some(T - 120)),
                ("failed exit=0", Some(T - 3600)),
                ("WORKED", Some(T - 3 * DAY))
            ]
        );
        assert_eq!(
            r.runs[0].log,
            Some(jobs::LogRef::Runner {
                name: "inbox-triage".into(),
                out: (40, None),
                err: (7, None)
            })
        );
        assert_eq!(
            r.runs[1].log,
            Some(jobs::LogRef::Runner {
                name: "inbox-triage".into(),
                out: (20, Some(40)),
                err: (0, Some(0))
            })
        );
        assert_eq!((r.runs_total, r.failed_total), (2, 1));
        assert_eq!(r.days.len(), RUN_DAYS as usize);
        assert_eq!(r.days.iter().map(|d| d.runs).sum::<u32>(), 2);
        assert_eq!(r.days.last().map(|d| (d.runs, d.failed)), Some((1, 1)));
    }

    /// The activity lines, newest first.
    fn assert_activity(r: &Runner) {
        // Activity newest first.
        assert_eq!(
            r.activity
                .iter()
                .map(|o| o.verdict.as_str())
                .collect::<Vec<_>>(),
            ["FAILED", "NOOP"]
        );
    }

    /// The calls block: the day, the week and the recent list.
    fn assert_calls(r: &Runner) {
        // Calls: the day has two, one failed; the week has all three.
        let d = &r.calls.day;
        assert_eq!(
            (d.calls, d.errors, d.tokens, d.cost, d.p50_ms),
            (2, 1, 30, Some(0.5), Some(1000))
        );
        let w = &r.calls.week;
        assert_eq!(
            (w.calls, w.errors, w.cost, w.p50_ms),
            (3, 1, Some(1.0), Some(3000))
        );
        assert!(!r.calls.partial);
        assert_eq!(r.calls.recent.first().map(|c| c.at), Some(T - 3600));
        assert_eq!(r.registry.calls.n_24h, 2);
    }

    /// The ingest block: the week's intake steps, newest first.
    fn assert_extras(r: &Runner) {
        // The ingest block: the week's intake steps, newest first.
        match &r.extras {
            Extras::Ingest {
                counts_7d,
                steps,
                partial,
            } => {
                assert_eq!(
                    counts_7d
                        .iter()
                        .map(|(k, v)| (k.as_str(), *v))
                        .collect::<Vec<_>>(),
                    [("filed", 1), ("left", 1), ("moved", 1)]
                );
                assert_eq!(
                    steps.iter().map(|s| s.text.full()).collect::<Vec<_>>(),
                    ["two", "one", "one"]
                );
                assert!(!partial);
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn a_runner_with_no_runs_is_an_empty_page_not_an_error() {
        let (_fx, paths) = fixture("empty");
        write(
            &paths.agents.join("quiet.conf"),
            "NAME=quiet\nKIND=oneshot\nSCHEDULE=daily\n",
        );
        let r = runner(&paths, "quiet", T, &HashMap::new()).unwrap();
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(r.runs.is_empty());
        assert_eq!((r.runs_total, r.state.as_str()), (0, "idle"));
        assert_eq!(r.days.iter().map(|d| d.runs).sum::<u32>(), 0);
        assert_eq!(r.calls.week, Totals::default());
        assert!(r.activity.is_empty() && r.status.is_empty());
        assert_eq!(r.extras, Extras::None);
    }

    #[test]
    fn the_page_lists_the_newest_runs_and_counts_the_older_ones_without_the_running_one() {
        let (_fx, paths) = fixture("many");
        let st = &paths.jobs.agentctl;
        write(&paths.agents.join("busy.conf"), "NAME=busy\n");
        let lines: Vec<String> = (0..25)
            .map(|i| ledger("busy", T - 3600 - i * 60, 5, "success", "NOOP", (0, 0)))
            .collect();
        write(&st.join("runs.jsonl"), &lines.join("\n"));
        write(
            &st.join("busy").join("run"),
            &format!("{} abcdef12 0 0\n", T - 30),
        );
        let r = runner(&paths, "busy", T, &HashMap::new()).unwrap();
        assert_eq!(
            r.runs.len(),
            PAGE_RUNS + 1,
            "the running row is on top of the page"
        );
        assert_eq!(r.runs[0].state, State::Running);
        assert_eq!((r.runs_total, r.runs_older), (25, 25 - PAGE_RUNS as u32));
    }

    #[test]
    fn an_unknown_runner_or_a_name_that_is_a_path_is_an_error() {
        let (_fx, paths) = fixture("unknown");
        assert_eq!(
            runner(&paths, "nobody", T, &HashMap::new()).unwrap_err(),
            "no runner named nobody"
        );
        for bad in ["../etc/passwd", "a/b", "", ".hidden"] {
            assert!(
                runner(&paths, bad, T, &HashMap::new())
                    .unwrap_err()
                    .contains("not a runner name"),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_timer_wins_over_the_status_next_and_an_unknown_detail_is_named() {
        let (_fx, paths) = fixture("timer");
        write(&paths.agents.join("t.conf"), "NAME=t\nDETAIL=nonsense\n");
        write(
            &paths.jobs.agentctl.join("t/status"),
            &format!("next={}\n", T + 900),
        );
        let timers = HashMap::from([("agentctl@t.service".to_string(), T + 60)]);
        let r = runner(&paths, "t", T, &timers).unwrap();
        assert_eq!(r.next, Some(T + 60));
        assert_eq!(
            r.errors,
            ["DETAIL=nonsense: not a known extras block (dispatch-verdicts, ask-judge, ingest, sentinel-watches)"]
        );
    }

    #[test]
    fn the_dispatch_block_counts_and_lists_the_newest_ten() {
        let (_fx, paths) = fixture("dispatch");
        write(
            &paths.agents.join("dispatch-judge.conf"),
            "NAME=dispatch-judge\nDETAIL=dispatch-verdicts\n",
        );
        let lines: Vec<String> = (0..12)
            .map(|i| {
                format!(
                    r#"{{"project":"p","key":"k{i}","verdict":"{}","at":"{}"}}"#,
                    if i % 2 == 0 { "dispatch" } else { "skip" },
                    iso(T - 3600 + i * 60)
                )
            })
            .collect();
        write(&paths.dispatch.join("verdicts.jsonl"), &lines.join("\n"));
        let r = runner(&paths, "dispatch-judge", T, &HashMap::new()).unwrap();
        match &r.extras {
            Extras::DispatchVerdicts { dispatch } => {
                assert_eq!(dispatch.recent.len(), PAGE_ROWS);
                assert_eq!(dispatch.recent[0].key, "k11");
                assert_eq!(dispatch.counts_24h.get("skip"), Some(&6));
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn the_sentinel_block_lists_trips_and_errors_first() {
        let (fx, paths) = fixture("sentinel");
        let (w, s) = (fx.0.join("watches"), fx.0.join("wc"));
        write(
            &paths.agents.join("sentinel.conf"),
            &format!(
                "NAME=sentinel\nDETAIL=sentinel-watches\nSENTINEL_WATCHES={}\nSENTINEL_STATE={}\n",
                w.display(),
                s.display()
            ),
        );
        for (n, sev) in [
            ("alpha", "normal"),
            ("bravo", "high"),
            ("charlie", "low"),
            ("delta", "normal"),
        ] {
            write(
                &w.join(format!("{n}.yaml")),
                &format!("name: {n}\nseverity: {sev}\n"),
            );
        }
        write(
            &w.join("bravo.yaml"),
            "name: bravo\nwhat: >-\n  The pool has a slot\n  free.\nwhere: one host\naction: >-\n  Free a slot.\nseverity: high\n",
        );
        write(&s.join("bravo.out"), "line one\nline two\n");
        write(&w.join("README.md"), "not a watch");
        write(&s.join("alpha.state"), "OK\n");
        write(&s.join("bravo.state"), "TRIP\n");
        write(&s.join("bravo.since"), &format!("{}\n", T - 60));
        write(&s.join("charlie.state"), "ERROR\n");
        let r = runner(&paths, "sentinel", T, &HashMap::new()).unwrap();
        match &r.extras {
            Extras::SentinelWatches { watches, tripped } => {
                assert_eq!(*tripped, 1, "bravo trips; charlie's ERROR is no trip");
                let got: Vec<(&str, &str)> = watches
                    .iter()
                    .map(|w| (w.watch.as_str(), w.state.as_str()))
                    .collect();
                assert_eq!(
                    got,
                    [
                        ("bravo", "TRIP"),
                        ("charlie", "ERROR"),
                        ("alpha", "OK"),
                        ("delta", "new")
                    ]
                );
                assert_eq!(
                    (watches[0].severity.as_str(), watches[0].since),
                    ("high", Some(T - 60))
                );
                // The fields a row opens to: folded blocks on one line, the probe's output.
                let b = &watches[0];
                assert_eq!(
                    (b.what.full(), b.place.full(), b.action.full()),
                    ("The pool has a slot free.", "one host", "Free a slot.")
                );
                assert_eq!(b.probe_output, "line one\nline two");
                assert_eq!(watches[1].probe_output, "", "no .out: nothing red to show");
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn instructions_mask_a_secret_looking_conf_line_as_the_conf_table_does() {
        let text = "--- gates in fleet-dispatch.conf (its caller) ---\nAPI_TOKEN=abc\nDB_PASSWORD=x y\nMAX_SLOTS=4\n  prose with FOO_KEY=v in it\n";
        assert_eq!(
            masked(text),
            "--- gates in fleet-dispatch.conf (its caller) ---\nAPI_TOKEN=(set)\nDB_PASSWORD=(set)\nMAX_SLOTS=4\n  prose with FOO_KEY=v in it\n"
        );
    }

    #[test]
    fn a_lanes_page_carries_judge_eval_prompts_and_any_other_runner_none() {
        let (_fx, mut paths) = fixture("instructions");
        let missing = paths.judge_eval.clone();
        paths.judge_eval = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/judge-eval")
            .display()
            .to_string();
        for (name, conf) in [
            ("lane", "PROMPT=\"$HOME/lane.md\"\n"),
            ("scored", "SCORE=plan-dispatched\n"),
            ("plain", "DESCRIPTION=no prompt\n"),
            ("broken", "PROMPT=/gone.md\n"),
            ("silent", "PROMPT=/x.md\n"),
        ] {
            write(&paths.agents.join(format!("{name}.conf")), conf);
        }
        let page = |p: &Paths, n: &str| runner(p, n, T, &HashMap::new()).unwrap();

        let r = page(&paths, "lane");
        assert_eq!(
            r.prompt_md,
            format!("instructions for lane from {}\n", paths.agents.display()),
            "judge-eval is asked about the confs this page reads"
        );
        assert_eq!(r.errors, Vec::<Shown>::new());

        // SCORE alone makes a lane too (its judges read fails here: the stand-in only does prompts).
        let r = page(&paths, "scored");
        assert!(r.prompt_md.starts_with("instructions for scored"));
        assert!(
            !errors(&r).iter().any(|e| e.starts_with("instructions")),
            "{:?}",
            r.errors
        );

        let r = page(&paths, "plain");
        assert_eq!((r.prompt_md.as_str(), r.errors.len()), ("", 0));

        // A failed read is an error line beside the text it did print, never an empty section.
        let r = page(&paths, "broken");
        assert_eq!(r.prompt_md, "model: sonnet\n");
        assert_eq!(
            r.errors,
            ["instructions: broken: PROMPT=/gone.md is not a readable file"]
        );
        let r = page(&paths, "silent");
        assert_eq!(r.prompt_md, "");
        assert_eq!(r.errors.len(), 1);
        assert!(
            errors(&r)[0].starts_with("instructions: ")
                && errors(&r)[0].contains("prompts silent exited"),
            "{:?}",
            r.errors
        );

        paths.judge_eval = missing;
        let r = page(&paths, "lane");
        assert_eq!(r.prompt_md, "");
        assert!(
            errors(&r)[0].starts_with(&format!("instructions: {}: ", paths.judge_eval)),
            "{:?}",
            r.errors
        );
    }
}

/// `every_watch`: the list Alerts' Watches draws, paused and quarantined included (Settings'
/// Watches read it until 2026-12-18).
#[cfg(test)]
mod every_watch_tests {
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
}
