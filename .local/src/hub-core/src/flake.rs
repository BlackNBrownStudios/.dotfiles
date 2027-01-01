//! The flake score: for every test case in the per-case ledger (`cases`), per arm and pooled, how
//! often it failed for a reason that was not the code under test, with a confidence bound, a
//! verdict and a cause. This is the one implementation of the Wilson bound and the verdict rules;
//! `hub-cases score` writes its output to `flake.json`, and agent-web, `quarantine.py lift` and
//! Sentinel read that and never recompute.
//!
//! | fact                    | home                                                                   |
//! |-------------------------|------------------------------------------------------------------------|
//! | the executions          | `cases::files` and `cases::read_file`, one ledger file per run attempt |
//! | the cause table, the lift bound | the repo's `flake-causes.json` at `CAUSES_REF` (`project_map::Registry::flake_causes`) |
//! | the score               | `<state>/ci/flake.json` (`$HUB_FLAKE_JSON` moves it), `hub-cases score` |
//!
//! A case's executions are grouped by tested commit (`sha`), in the order they started:
//! - **flip**: one commit with a pass and a fail. Every fail on it is flake evidence (`f`).
//! - **lone red**: a commit with fails only, whose neighbours (the commits before and after it in
//!   the same case) did not fail. It is flake evidence only when it was tested on main, which is
//!   expected to be green; on a branch it may be the change's own real red, so it is left out of
//!   `f` and counted in `unproven`.
//! - **break**: two or more failing commits in a row. A real regression, fixed or not: left out of
//!   `f`. A break that is still the case's latest state is the verdict `broken`.
//! - `n` is every pass plus every fail counted in `f`, so a left-out fail does not make a case
//!   look worse, and its passes still make it look better.
//! - **order flip**: in one run the case failed in a batch and passed alone.
//!
//! The verdict: `broken`, else `flaky` when `f > 0`, else `stable` when the Wilson upper bound is
//! at or under the lift bound, else `thin` (too few runs to say). The lift bound is the table's
//! `policy.liftBound.value`; without a table it is `DEFAULT_LIFT_BOUND`, and the output says so.
//!
//! Infra is left out where the ledger is written (`cases`): a skipped or `NOT RUN` case, a
//! cancelled one and a mass-red run have no rows, so they add no `f` to any case.
//!
//! The suite's false-red rate is counted from the same rows: a gate run is red when a class failed
//! in it (`cases::class_share`), and it is a false red when each class (or bats file) that went red
//! in it passed in a later gate run of the same tested commit. A run that never re-ran a red class
//! clears nothing: two branches' class runs share a commit, and a main run of three other classes
//! once read as clearing reds it never re-ran. Nor does a run started before the red
//! run's failed cases began (the run folder's stamp in `dir`): it was started beside the red, not
//! after it, as a fan-out of repeats is, and nine runs one session started in 13 seconds once read
//! as a red re-run green.
//! A run with no rows (an infra mark) is in neither count. The rate is counted
//! twice: over the whole ledger (`false_red`) and over the policy window ending at the score's
//! `generated_at` (`false_red_window`, 7 days by `policy.gateFalseRedBudget.windowDays`) against
//! the policy's budget, which is the number Sentinel's `flake-false-red` watch reads.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::cases::{self, Row};

/// The z of a 95% interval.
pub const WILSON_Z: f64 = 1.96;
/// A case failing this many commits in a row is broken, not flaky. Provisional: two commits is the
/// least that tells a break from a lone red; revisit when a lone red is read as a break.
pub const BROKEN_STREAK: usize = 2;
/// The lift bound when no cause table gives one: 5%, 73 clean runs with no fail.
pub const DEFAULT_LIFT_BOUND: f64 = 0.05;
/// The branches a commit is tested on that are expected to be green.
pub const MAIN_BRANCHES: [&str; 2] = ["main", "master"];
/// The commit the cause table is read at, in the repo's checkout: the base as last fetched, never
/// the working tree, which may sit on a branch or behind a move of the table.
pub const CAUSES_REF: &str = "origin/main";
/// The lane whose runs the false-red rate counts.
pub const GATE_LANE: &str = "gate";
/// The gate false-red budget when no cause table gives one: 0.5% of gate runs. Provisional: the
/// table's `policy.gateFalseRedBudget` is the home; revisit when the rate holds under it 2 weeks.
pub const DEFAULT_FALSE_RED_BUDGET: f64 = 0.005;
/// The days the false-red budget is counted over when no cause table gives them.
pub const DEFAULT_FALSE_RED_DAYS: i64 = 7;

/// The Wilson score interval's upper bound for `f` fails in `n` executions (1.0 for none).
pub fn wilson_upper(f: u64, n: u64) -> f64 {
    if n == 0 {
        return 1.0;
    }
    let (f, n) = (f as f64, n as f64);
    let (p, z2) = (f / n, WILSON_Z * WILSON_Z);
    let centre = p + z2 / (2.0 * n);
    let spread = WILSON_Z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt();
    ((centre + spread) / (1.0 + z2 / n)).min(1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Worst last: a class takes the greatest of its cases.
    Stable,
    Thin,
    Flaky,
    Broken,
}

/// One cause of the table: its name (`id`), the arm that names it when a case fails there alone,
/// and the regexes of the failure messages it takes.
#[derive(Debug)]
pub struct CauseDef {
    pub id: String,
    pub arm_key: Option<String>,
    pub signatures: Vec<Regex>,
}

/// The repo's cause table: `flake-causes.json`.
#[derive(Debug)]
pub struct Causes {
    pub path: PathBuf,
    pub causes: Vec<CauseDef>,
    /// `policy.liftBound.value`, when the table gives one.
    pub lift_bound: Option<f64>,
    /// `policy.gateFalseRedBudget.value`, when the table gives one.
    pub false_red_budget: Option<f64>,
    /// `policy.gateFalseRedBudget.windowDays`, when the table gives it.
    pub false_red_days: Option<i64>,
}

impl Causes {
    /// The table in `text`; `path` names where it was read (`origin/main:<file>`) in errors and in
    /// the score's `*_from` fields.
    pub fn parse(text: &str, path: &Path) -> Result<Causes, String> {
        let v: Value =
            serde_json::from_str(text).map_err(|e| format!("{}: {e}", path.display()))?;
        let list = v
            .get("causes")
            .and_then(Value::as_array)
            .ok_or(format!("{}: no `causes` list", path.display()))?;
        let mut causes = vec![];
        for c in list {
            let name = c
                .get("name")
                .and_then(Value::as_str)
                .ok_or(format!("{}: a cause has no name", path.display()))?
                .to_string();
            let mut signatures = vec![];
            for s in c
                .get("signatures")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let re = s.get("regex").and_then(Value::as_str).ok_or(format!(
                    "{}: cause {name}: a signature has no regex",
                    path.display()
                ))?;
                signatures.push(
                    Regex::new(re).map_err(|e| {
                        format!("{}: cause {name}: regex {re:?}: {e}", path.display())
                    })?,
                );
            }
            causes.push(CauseDef {
                id: name,
                arm_key: c.get("arm").and_then(Value::as_str).map(str::to_string),
                signatures,
            });
        }
        let lift_bound = v.pointer("/policy/liftBound/value").and_then(Value::as_f64);
        let policy = "/policy/gateFalseRedBudget";
        Ok(Causes {
            path: path.to_path_buf(),
            causes,
            lift_bound,
            false_red_budget: v
                .pointer(&format!("{policy}/value"))
                .and_then(Value::as_f64),
            false_red_days: v
                .pointer(&format!("{policy}/windowDays"))
                .and_then(Value::as_i64)
                .filter(|d| *d > 0),
        })
    }

    /// The first cause, in table order, with a signature that matches `message`.
    pub fn classify(&self, message: &str) -> Option<&str> {
        self.causes
            .iter()
            .find(|c| c.signatures.iter().any(|s| s.is_match(message)))
            .map(|c| c.id.as_str())
    }

    /// The first cause that names `arm`: a case failing there alone takes it.
    fn named_by_arm(&self, arm: &str) -> Option<&str> {
        self.causes
            .iter()
            .find(|c| c.arm_key.as_deref() == Some(arm))
            .map(|c| c.id.as_str())
    }
}

/// What a score reads: a window, a case filter, and the cause table.
#[derive(Debug, Default, Clone)]
pub struct Opts {
    /// Executions started at or after this, unix seconds.
    pub since: Option<i64>,
    /// Executions started before this, unix seconds.
    pub until: Option<i64>,
    /// A substring of the case's full name.
    pub case: Option<String>,
    /// A test class, exactly.
    pub class: Option<String>,
}

/// The arm an execution ran in: how the run differed from the gate's normal one.
pub fn arm_of(r: &Row) -> String {
    if r.role == "repeat" {
        "repeat".into()
    } else if !r.seed.is_empty() {
        "random-order".into()
    } else if !r.frame_ms.is_empty() {
        format!("frame_ms={}", r.frame_ms)
    } else {
        "normal".into()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Block {
    /// Clean executions: every pass and every fail counted in `f`.
    pub n: u64,
    /// Fails that are flake evidence.
    pub f: u64,
    /// Commits with a pass and a fail.
    pub flips: u64,
    /// Runs where the case failed in a batch and passed alone.
    pub order_flips: u64,
    /// Fails left out because they may be the change's own red or a break.
    pub unproven: u64,
    pub p_hat: f64,
    /// The Wilson 95% upper bound of `p_hat`.
    pub upper: f64,
    pub verdict: Verdict,
}

/// One execution, as compact as the ledger's 2 million rows need.
struct Exec {
    at: i64,
    run: u64,
    attempt: u32,
    sha: u32,
    pass: bool,
    batch: bool,
    main: bool,
    arm: u32,
    msg: u32,
}

/// A fail that counted in `f`, kept to name its cause.
struct Evidence {
    msg: u32,
    arm: u32,
    batch: bool,
}

/// Scores `execs` as one group.
fn evaluate(mut execs: Vec<&Exec>, lift: f64) -> (Block, Vec<Evidence>) {
    execs.sort_by_key(|e| (e.at, e.run, e.attempt));
    // commits in the order they were first tested
    let mut order: Vec<u32> = vec![];
    let mut per: HashMap<u32, Vec<&Exec>> = HashMap::new();
    for e in &execs {
        per.entry(e.sha)
            .or_insert_with(|| {
                order.push(e.sha);
                vec![]
            })
            .push(e);
    }
    let failing = |sha: &u32| per[sha].iter().all(|e| !e.pass);
    // a break is read over main's commits alone: two unrelated branches failing back to back are
    // not one, and a branch's green does not end a break on main
    let on_main = |sha: &u32| per[sha].iter().any(|e| e.main);
    let main_order: Vec<u32> = order.iter().copied().filter(|s| on_main(s)).collect();
    let mut counted = vec![];
    let (mut passes, mut flips, mut unproven) = (0u64, 0u64, 0u64);
    for sha in &order {
        let es = &per[sha];
        let fails = es.iter().filter(|e| !e.pass).count() as u64;
        passes += es.len() as u64 - fails;
        if fails == 0 {
            continue;
        }
        let flip = (fails as usize) < es.len();
        let lone_on_main = !flip
            && main_order.iter().position(|s| s == sha).is_some_and(|i| {
                !(main_order.get(i + 1).is_some_and(failing)
                    || i > 0 && failing(&main_order[i - 1]))
            });
        if flip {
            flips += 1;
        }
        if flip || lone_on_main {
            counted.extend(es.iter().filter(|e| !e.pass).map(|e| Evidence {
                msg: e.msg,
                arm: e.arm,
                batch: e.batch,
            }));
        } else {
            unproven += fails;
        }
    }
    let trailing = main_order.iter().rev().take_while(|s| failing(s)).count();
    let mut runs: HashMap<(u64, u32), (bool, bool)> = HashMap::new();
    for e in &execs {
        let r = runs.entry((e.run, e.attempt)).or_default();
        r.0 |= e.batch && !e.pass;
        r.1 |= !e.batch && e.pass;
    }
    let order_flips = runs.values().filter(|(b, s)| *b && *s).count() as u64;
    let f = counted.len() as u64;
    let n = passes + f;
    let verdict = if trailing >= BROKEN_STREAK {
        Verdict::Broken
    } else if f > 0 {
        Verdict::Flaky
    } else if n > 0 && wilson_upper(0, n) <= lift {
        Verdict::Stable
    } else {
        Verdict::Thin
    };
    let block = Block {
        n,
        f,
        flips,
        order_flips,
        unproven,
        p_hat: if n == 0 { 0.0 } else { f as f64 / n as f64 },
        upper: wilson_upper(f, n),
        verdict,
    };
    (block, counted)
}

#[derive(Debug, Serialize)]
pub struct CaseScore {
    pub class: String,
    pub fullname: String,
    /// By arm: `normal`, `frame_ms=250`, `random-order`, `repeat`.
    pub arms: BTreeMap<String, Block>,
    pub pooled: Block,
    /// Why it flakes: the table's cause, `unclassified` when none fits; None for a case with no
    /// flake evidence, or when no table was read.
    #[serde(rename = "cause")]
    pub cause_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ClassScore {
    pub cases: u64,
    pub n: u64,
    pub f: u64,
    pub flips: u64,
    pub order_flips: u64,
    pub upper: f64,
    /// The worst verdict of its cases.
    pub verdict: Verdict,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct FalseRed {
    /// Gate runs with rows.
    pub runs: u64,
    /// Gate runs red where a later run of the same tested commit was green.
    pub false_red: u64,
    pub rate: f64,
}

/// One false-red gate run and the classes that went red in it, as `tier/class` (a bats file as
/// `tier/report/<file>`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FalseRedRun {
    pub run: u64,
    pub attempt: u32,
    /// When it started, unix seconds.
    pub at: i64,
    pub classes: Vec<String>,
}

/// The false-red rate over the policy window ending at the score's `generated_at`, against the
/// policy's budget.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct FalseRedWindow {
    pub days: i64,
    /// The window's start, unix seconds.
    pub from: i64,
    pub budget: f64,
    /// The cause table that gave the budget, or `default`.
    pub budget_from: String,
    #[serde(flatten)]
    pub counts: FalseRed,
    /// The rate is over the budget, with at least one gate run counted.
    pub over: bool,
    /// The runs `counts.false_red` counts, oldest first.
    pub false_red_runs: Vec<FalseRedRun>,
}

#[derive(Debug, Serialize)]
pub struct Score {
    pub generated_at: i64,
    pub repo: String,
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// The cause table read, None when the repo has none here (no cause is then named).
    pub causes_from: Option<String>,
    pub lift_bound: f64,
    pub lift_bound_from: String,
    pub runs_read: u64,
    pub executions: u64,
    pub false_red: FalseRed,
    pub false_red_window: FalseRedWindow,
    pub classes: BTreeMap<String, ClassScore>,
    pub cases: BTreeMap<String, CaseScore>,
}

/// A gate run as the false-red count reads it: its tested commit, its start and id (the order),
/// and the classes it ran and those that went red, each interned as `tier/class` (a bats report's
/// as `tier/report/<file>`), with when each red class's failed cases began (`seen`, one per `red`:
/// no run started before then re-ran them).
struct GateRun {
    sha: u32,
    at: i64,
    run: (u64, u32),
    ran: Vec<u32>,
    red: Vec<u32>,
    seen: Vec<i64>,
}

/// Each `tier/class` that failed in `gate` and the earliest run folder it failed in began. A report
/// or bundle row has no stamp, so its class is not in it and falls back to the run's start.
fn failed_began(gate: &[Row]) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for r in gate.iter().filter(|r| r.result == "failed") {
        if let Some(t) = folder_began(&r.dir) {
            let e = out.entry(format!("{}/{}", r.tier, r.class)).or_insert(t);
            *e = (*e).min(t);
        }
    }
    out
}

/// When a run folder (`Logs/test-runs/<UTC stamp>-<tier>`, a row's `dir`) began, unix seconds;
/// None for a row with no stamp. The stamp is the runner's clock, named UTC; a runner is
/// NTP-synced, and a stamp before the run's start is clamped to it where it is read.
fn folder_began(dir: &str) -> Option<i64> {
    let stamp = dir.get(..16)?;
    let at = jiff::civil::DateTime::strptime("%Y%m%dT%H%M%SZ", stamp).ok()?;
    let at = at.to_zoned_datetime(jiff::tz::TimeZone::UTC).ok()?;
    Some(at.timestamp().as_second())
}

/// Reads a ledger run by run, then scores it.
pub struct Scorer {
    opts: Opts,
    strings: Vec<String>,
    interned: HashMap<String, u32>,
    cases: HashMap<u32, (u32, Vec<Exec>)>,
    /// One per gate run with rows.
    gate: Vec<GateRun>,
    runs_read: u64,
    executions: u64,
}

impl Scorer {
    pub fn new(opts: Opts) -> Scorer {
        // index 0 is "none": a pass has no message
        Scorer {
            opts,
            strings: vec![String::new()],
            interned: HashMap::from([(String::new(), 0)]),
            cases: HashMap::new(),
            gate: vec![],
            runs_read: 0,
            executions: 0,
        }
    }

    fn intern(&mut self, s: &str) -> u32 {
        if let Some(i) = self.interned.get(s) {
            return *i;
        }
        let i = self.strings.len() as u32;
        self.strings.push(s.to_string());
        self.interned.insert(s.to_string(), i);
        i
    }

    /// A run's gate rows as the false-red count reads them; None when it has none.
    fn gate_run(&mut self, gate: &[Row]) -> Option<GateRun> {
        let first = gate.first()?;
        // a bats report has no classes: each file is one, red when any of its cases failed
        let mut classes: BTreeMap<String, bool> = cases::class_reds(gate)
            .into_iter()
            .map(|((tier, class), red)| (format!("{tier}/{class}"), red))
            .collect();
        for r in gate.iter().filter(|r| r.source == "report") {
            *classes
                .entry(format!("{}/report/{}", r.tier, r.class))
                .or_default() |= r.result == "failed";
        }
        let began = failed_began(gate);
        let (mut ran, mut red, mut seen) = (vec![], vec![], vec![]);
        for (class, failed) in classes {
            let i = self.intern(&class);
            ran.push(i);
            if failed {
                red.push(i);
                seen.push(
                    began
                        .get(&class)
                        .map_or(first.started, |t| (*t).max(first.started)),
                );
            }
        }
        Some(GateRun {
            sha: self.intern(&first.sha),
            at: first.started,
            run: (first.run, first.attempt),
            ran,
            red,
            seen,
        })
    }

    /// One ledger file's rows: a run attempt.
    pub fn add_run(&mut self, rows: Vec<Row>) {
        let in_window = |r: &Row| {
            self.opts.since.is_none_or(|s| r.started >= s)
                && self.opts.until.is_none_or(|u| r.started < u)
        };
        let rows: Vec<Row> = rows.into_iter().filter(|r| in_window(r)).collect();
        if rows.is_empty() {
            return;
        }
        self.runs_read += 1;
        let gate: Vec<Row> = rows
            .iter()
            .filter(|r| r.lane == GATE_LANE)
            .cloned()
            .collect();
        if let Some(run) = self.gate_run(&gate) {
            self.gate.push(run);
        }
        for r in rows {
            if self.opts.class.as_ref().is_some_and(|c| *c != r.class)
                || self
                    .opts
                    .case
                    .as_ref()
                    .is_some_and(|c| !r.fullname.contains(c.as_str()))
            {
                continue;
            }
            self.executions += 1;
            let case = self.intern(&r.fullname);
            let class = self.intern(&r.class);
            let e = Exec {
                at: r.started,
                run: r.run,
                attempt: r.attempt,
                sha: self.intern(&r.sha),
                pass: r.result == "passed",
                batch: r.role == "batch",
                main: MAIN_BRANCHES.contains(&r.branch.as_str()),
                arm: self.intern(&arm_of(&r)),
                msg: if r.result == "passed" {
                    0
                } else {
                    self.intern(r.message.full())
                },
            };
            self.cases
                .entry(case)
                .or_insert_with(|| (class, vec![]))
                .1
                .push(e);
        }
    }

    /// The false-red count over the gate runs started at or after `since`, and the false reds,
    /// oldest first: a red run is false when each class that went red in it passed in a later run
    /// of the same commit, one started once the red run's failed cases had begun.
    fn false_red(&self, since: i64) -> (FalseRed, Vec<&GateRun>) {
        let mut by_sha: HashMap<u32, Vec<&GateRun>> = HashMap::new();
        for g in self.gate.iter().filter(|g| g.at >= since) {
            by_sha.entry(g.sha).or_default().push(g);
        }
        let mut found: Vec<&GateRun> = vec![];
        for runs in by_sha.values_mut() {
            runs.sort_by_key(|g| (g.at, g.run));
            let is_false = |(i, g): &(usize, &&GateRun)| {
                !g.red.is_empty()
                    && g.red.iter().zip(&g.seen).all(|(c, seen)| {
                        runs[i + 1..].iter().any(|later| {
                            later.at >= *seen && later.ran.contains(c) && !later.red.contains(c)
                        })
                    })
            };
            found.extend(runs.iter().enumerate().filter(is_false).map(|(_, g)| *g));
        }
        found.sort_by_key(|g| (g.at, g.run));
        let false_red = found.len() as u64;
        let runs = by_sha.values().map(|v| v.len() as u64).sum::<u64>();
        let counts = FalseRed {
            runs,
            false_red,
            rate: if runs == 0 {
                0.0
            } else {
                false_red as f64 / runs as f64
            },
        };
        (counts, found)
    }

    fn false_red_run(&self, g: &GateRun) -> FalseRedRun {
        FalseRedRun {
            run: g.run.0,
            attempt: g.run.1,
            at: g.at,
            classes: g
                .red
                .iter()
                .map(|c| self.strings[*c as usize].clone())
                .collect(),
        }
    }

    /// The false-red rate over the policy window ending at `now`, against the policy's budget.
    fn false_red_window(&self, causes: Option<&Causes>, now: i64) -> FalseRedWindow {
        let days = causes
            .and_then(|c| c.false_red_days)
            .unwrap_or(DEFAULT_FALSE_RED_DAYS);
        let budget = causes
            .and_then(|c| c.false_red_budget)
            .unwrap_or(DEFAULT_FALSE_RED_BUDGET);
        let from = now - days * 86_400;
        let (counts, found) = self.false_red(from);
        FalseRedWindow {
            days,
            from,
            budget,
            budget_from: match causes.and_then(|c| c.false_red_budget.map(|_| &c.path)) {
                Some(p) => p.display().to_string(),
                None => "default".to_string(),
            },
            over: counts.runs > 0 && counts.rate > budget,
            counts,
            false_red_runs: found.into_iter().map(|g| self.false_red_run(g)).collect(),
        }
    }

    pub fn finish(self, repo: &str, causes: Option<&Causes>, now: i64) -> Score {
        let lift = causes
            .and_then(|c| c.lift_bound)
            .unwrap_or(DEFAULT_LIFT_BOUND);
        let lift_from = match causes.and_then(|c| c.lift_bound.map(|_| &c.path)) {
            Some(p) => p.display().to_string(),
            None => "default".to_string(),
        };
        let (false_red, _) = self.false_red(i64::MIN);
        let false_red_window = self.false_red_window(causes, now);
        let mut out = BTreeMap::new();
        let mut classes: BTreeMap<String, ClassScore> = BTreeMap::new();
        for (case, (class, execs)) in &self.cases {
            let mut by_arm: BTreeMap<u32, Vec<&Exec>> = BTreeMap::new();
            for e in execs {
                by_arm.entry(e.arm).or_default().push(e);
            }
            let arms = by_arm
                .into_iter()
                .map(|(a, es)| (self.strings[a as usize].clone(), evaluate(es, lift).0))
                .collect();
            let (pooled, evidence) = evaluate(execs.iter().collect(), lift);
            let cause = causes.and_then(|t| self.cause(t, &evidence));
            let class = self.strings[*class as usize].clone();
            let c = classes.entry(class.clone()).or_insert(ClassScore {
                cases: 0,
                n: 0,
                f: 0,
                flips: 0,
                order_flips: 0,
                upper: 1.0,
                verdict: Verdict::Stable,
            });
            c.cases += 1;
            c.n += pooled.n;
            c.f += pooled.f;
            c.flips += pooled.flips;
            c.order_flips += pooled.order_flips;
            c.verdict = c.verdict.max(pooled.verdict);
            out.insert(
                self.strings[*case as usize].clone(),
                CaseScore {
                    class,
                    fullname: self.strings[*case as usize].clone(),
                    arms,
                    pooled,
                    cause_id: cause,
                },
            );
        }
        for c in classes.values_mut() {
            c.upper = wilson_upper(c.f, c.n);
        }
        Score {
            generated_at: now,
            repo: repo.to_string(),
            since: self.opts.since,
            until: self.opts.until,
            causes_from: causes.map(|c| c.path.display().to_string()),
            lift_bound: lift,
            lift_bound_from: lift_from,
            runs_read: self.runs_read,
            executions: self.executions,
            false_red,
            false_red_window,
            classes,
            cases: out,
        }
    }

    /// The cause of a case's flake evidence: the table's first signature match of each failure,
    /// the one most failures took (the table's order breaks a tie); with no match, the cause naming
    /// the one arm every fail came from (`batch` for a fail only in a batch); else `unclassified`.
    fn cause(&self, t: &Causes, evidence: &[Evidence]) -> Option<String> {
        if evidence.is_empty() {
            return None;
        }
        let mut votes: HashMap<&str, usize> = HashMap::new();
        for e in evidence {
            if let Some(c) = t.classify(&self.strings[e.msg as usize]) {
                *votes.entry(c).or_default() += 1;
            }
        }
        let by_votes = t
            .causes
            .iter()
            .filter_map(|c| votes.get(c.id.as_str()).map(|v| (*v, &c.id)))
            .fold(None::<(usize, &String)>, |best, (v, n)| match best {
                Some((bv, _)) if bv >= v => best,
                _ => Some((v, n)),
            });
        if let Some((_, name)) = by_votes {
            return Some(name.clone());
        }
        let arms: Vec<&str> = evidence
            .iter()
            .map(|e| self.strings[e.arm as usize].as_str())
            .collect();
        let only_arm = arms
            .iter()
            .all(|a| *a == arms[0] && *a != "normal")
            .then_some(arms[0]);
        let named = only_arm.and_then(|a| t.named_by_arm(a)).or_else(|| {
            evidence
                .iter()
                .all(|e| e.batch)
                .then(|| t.named_by_arm("batch"))
                .flatten()
        });
        Some(named.unwrap_or("unclassified").to_string())
    }
}

/// Scores a repo's whole ledger under `root`.
pub fn score_repo(
    root: &Path,
    repo: &str,
    opts: Opts,
    causes: Option<&Causes>,
    now: i64,
) -> Result<Score, String> {
    let mut s = Scorer::new(opts);
    for f in cases::files(root, repo) {
        s.add_run(cases::read_file(&f)?);
    }
    Ok(s.finish(repo, causes, now))
}

/// `hub-cases score --if-stale` rescores no sooner than this after the last write, whatever moved
/// (the unit runs every 10 min and a whole score is minutes of CPU; readers allow `FLAKE_STALE_SECS`).
pub const SCORE_MIN_SECS: i64 = 3600; // mechanism: a CPU floor 36x under the 36 h staleness bound readers enforce, not an operator choice
/// Nor sooner than this when the ledger and the cause tables are the ones the last score read (only
/// the rolling false-red window has moved).
pub const SCORE_IDLE_SECS: i64 = 6 * 3600; // mechanism: the false-red window is days, so hours of drift change no verdict

/// Whether the score on disk, `age_secs` old, still stands: young, or older but over the same
/// inputs and not yet idle-old.
pub fn score_current(age_secs: i64, same_inputs: bool) -> bool {
    age_secs < SCORE_MIN_SECS || (same_inputs && age_secs < SCORE_IDLE_SECS)
}

/// A fingerprint of what a whole score reads: each ledger file's name, size and mtime, and each
/// repo's cause table. Equal keys mean the same rows and causes (`DefaultHasher`'s output is not
/// promised across toolchains: a rebuild that changes it just rescores once).
pub fn inputs_key(root: &Path, scored: &[(String, Option<&Causes>)]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (repo, causes) in scored {
        repo.hash(&mut h);
        format!("{causes:?}").hash(&mut h);
        for f in cases::files(root, repo) {
            let m = std::fs::metadata(&f).ok();
            f.hash(&mut h);
            m.as_ref().map(|m| m.len()).hash(&mut h);
            m.and_then(|m| m.modified().ok()).hash(&mut h);
        }
    }
    format!("{:016x}", h.finish())
}

/// The sidecar that holds the inputs key of the score in `flake_json`.
pub fn key_path(flake_json: &Path) -> PathBuf {
    let mut n = flake_json.file_name().unwrap_or_default().to_os_string();
    n.push(".key");
    flake_json.with_file_name(n)
}

/// Where `flake.json` is: `$HUB_FLAKE_JSON`, else `<state>/ci/flake.json`.
pub fn flake_json() -> PathBuf {
    agent_core::paths::env_path("HUB_FLAKE_JSON")
        .unwrap_or_else(|| agent_core::paths::state_home().join("ci/flake.json"))
}

/// The repos that have a ledger directory under `root`, as OWNER/NAME.
pub fn repos(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter_map(|d| d.split_once('_').map(|(o, n)| format!("{o}/{n}")))
        .collect();
    v.sort();
    v
}

/// OWNER/NAME of the one ledger repo a name (or owner/name, without case) picks.
pub fn resolve_repo(root: &Path, name: &str) -> Result<String, String> {
    let hit: Vec<String> = repos(root)
        .into_iter()
        .filter(|r| {
            if name.contains('/') {
                r.eq_ignore_ascii_case(name)
            } else {
                r.rsplit('/')
                    .next()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            }
        })
        .collect();
    match hit.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("no ledger for {name} under {}", root.display())),
        many => Err(format!("{name} is ambiguous: {}", many.join(", "))),
    }
}

/// Writes `doc` to `path` whole or not at all.
pub fn write_json(path: &Path, doc: &Value) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    agent_core::files::replace(path, format!("{doc}\n"))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The cases with flake evidence or a break, worst first: verdict, cause, counts, name.
pub fn causes_table(s: &Score) -> String {
    let mut hit: Vec<&CaseScore> = s
        .cases
        .values()
        .filter(|c| c.pooled.f > 0 || c.pooled.verdict == Verdict::Broken)
        .collect();
    hit.sort_by(|a, b| {
        (b.pooled.verdict, b.pooled.f, &a.fullname).cmp(&(
            a.pooled.verdict,
            a.pooled.f,
            &b.fullname,
        ))
    });
    let mut out = format!(
        "{}: {} cases with flake evidence or a break\n",
        s.repo,
        hit.len()
    );
    for c in hit {
        out.push_str(&format!(
            "{:?}\t{}\t{}/{}\t{}\n",
            c.pooled.verdict,
            c.cause_id.as_deref().unwrap_or("-"),
            c.pooled.f,
            c.pooled.n,
            c.fullname
        ));
    }
    out
}

/// A few lines of what a score found.
pub fn summary(s: &Score) -> String {
    let mut by = BTreeMap::<Verdict, u64>::new();
    for c in s.cases.values() {
        *by.entry(c.pooled.verdict).or_default() += 1;
    }
    let says: Vec<String> = by.iter().map(|(v, n)| format!("{n} {v:?}")).collect();
    let w = &s.false_red_window;
    format!(
        "{}: {} cases from {} runs ({}); gate false-red {} of {} runs ({:.2}%), {}d {} of {} ({:.2}%) against a {:.2}% budget; lift bound {} from {}\n",
        s.repo,
        s.cases.len(),
        s.runs_read,
        says.join(", "),
        s.false_red.false_red,
        s.false_red.runs,
        100.0 * s.false_red.rate,
        w.days,
        w.counts.false_red,
        w.counts.runs,
        100.0 * w.counts.rate,
        100.0 * w.budget,
        s.lift_bound,
        s.lift_bound_from
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_young_score_stands_and_an_old_one_stands_only_over_the_same_inputs() {
        assert!(score_current(60, false));
        assert!(!score_current(SCORE_MIN_SECS, false));
        assert!(score_current(SCORE_MIN_SECS, true));
        assert!(score_current(SCORE_IDLE_SECS - 1, true));
        assert!(!score_current(SCORE_IDLE_SECS, true));
    }

    #[test]
    fn the_inputs_key_moves_with_a_ledger_file_and_with_the_causes() {
        let d = std::env::temp_dir().join(format!("flake-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let dir = d.join("o_r");
        std::fs::create_dir_all(&dir).unwrap();
        let repos = [("o/r".to_string(), None)];
        let empty = inputs_key(&d, &repos);
        assert_eq!(empty, inputs_key(&d, &repos));
        std::fs::write(dir.join("1.gz"), b"x").unwrap();
        let one = inputs_key(&d, &repos);
        assert_ne!(empty, one);
        std::fs::write(dir.join("1.gz"), b"xy").unwrap();
        assert_ne!(one, inputs_key(&d, &repos));
        let c = Causes {
            path: "p".into(),
            causes: vec![],
            lift_bound: Some(0.1),
            false_red_budget: None,
            false_red_days: None,
        };
        let with = [("o/r".to_string(), Some(&c))];
        assert_ne!(inputs_key(&d, &repos), inputs_key(&d, &with));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A row of one execution; `at` is the start and also the run id.
    fn row(case: &str, sha: &str, at: i64, pass: bool) -> Row {
        Row {
            run: at as u64,
            attempt: 1,
            started: at,
            branch: "main".into(),
            sha: sha.into(),
            lane: "gate".into(),
            role: "solo".into(),
            source: "results".into(),
            class: "C".into(),
            fullname: case.into(),
            result: if pass { "passed" } else { "failed" }.into(),
            ..Default::default()
        }
    }

    fn score(rows: Vec<Row>) -> Score {
        score_with(rows, None)
    }

    fn score_with(rows: Vec<Row>, causes: Option<&Causes>) -> Score {
        let mut s = Scorer::new(Opts::default());
        // one run per row, the way a lone execution is its own run
        for r in rows {
            s.add_run(vec![r]);
        }
        s.finish("o/r", causes, 0)
    }

    /// `n` passes on `n` commits.
    fn passes(case: &str, n: i64, from: i64) -> Vec<Row> {
        (0..n)
            .map(|i| row(case, &format!("p{}", from + i), from + i, true))
            .collect()
    }

    #[test]
    fn the_wilson_bound_is_the_documented_one() {
        // 0 fails: 3.84 / (n + 3.84)
        assert!(
            (wilson_upper(0, 73) - 0.04999).abs() < 1e-4,
            "{}",
            wilson_upper(0, 73)
        );
        assert!((wilson_upper(0, 10) - 0.2775).abs() < 1e-3);
        // a known interval: 1 of 41
        assert!(
            (wilson_upper(1, 41) - 0.12595).abs() < 1e-4,
            "{}",
            wilson_upper(1, 41)
        );
        assert_eq!(wilson_upper(0, 0), 1.0);
    }

    #[test]
    fn zero_of_73_clean_is_stable_and_zero_of_10_is_thin() {
        let s = score(passes("T.A", 73, 100));
        let c = &s.cases["T.A"].pooled;
        assert_eq!((c.n, c.f, c.flips), (73, 0, 0));
        assert_eq!(c.verdict, Verdict::Stable);
        assert!((c.upper - 0.04999).abs() < 1e-4);
        // negative control: the same 0 fails over 10 runs is not stable
        let s = score(passes("T.B", 10, 100));
        assert_eq!(s.cases["T.B"].pooled.verdict, Verdict::Thin);
    }

    #[test]
    fn one_of_41_with_a_flip_is_flaky() {
        let mut rows = passes("T.A", 40, 100);
        rows.push(row("T.A", "p100", 1000, false)); // the commit p100 also passed
        let s = score(rows);
        let c = &s.cases["T.A"].pooled;
        assert_eq!((c.n, c.f, c.flips), (41, 1, 1));
        assert_eq!(c.verdict, Verdict::Flaky);
    }

    #[test]
    fn a_batch_fail_with_a_solo_pass_in_one_run_is_an_order_flip() {
        let mut batch = row("T.A", "s1", 5, false);
        batch.role = "batch".into();
        let solo = row("T.A", "s1", 5, true);
        let mut s = Scorer::new(Opts::default());
        s.add_run(vec![batch, solo]);
        let s = s.finish("o/r", None, 0);
        let c = &s.cases["T.A"].pooled;
        assert_eq!((c.n, c.f, c.flips, c.order_flips), (2, 1, 1, 1));
        assert_eq!(c.verdict, Verdict::Flaky);
    }

    #[test]
    fn a_branch_fail_with_no_same_commit_pass_is_not_flake_evidence() {
        let mut rows = passes("T.A", 20, 100);
        let mut red = row("T.A", "mine", 500, false);
        red.branch = "agent-1-fix".into();
        rows.push(red);
        let s = score(rows);
        let c = &s.cases["T.A"].pooled;
        // its passes count, the possible real red does not
        assert_eq!((c.n, c.f, c.unproven), (20, 0, 1));
        assert_eq!(c.verdict, Verdict::Thin);
        // negative control: the same lone fail on main is flake evidence
        let mut rows = passes("T.A", 20, 100);
        rows.push(row("T.A", "mine", 500, false));
        let s = score(rows);
        let c = &s.cases["T.A"].pooled;
        assert_eq!((c.n, c.f, c.unproven), (21, 1, 0));
        assert_eq!(c.verdict, Verdict::Flaky);
    }

    #[test]
    fn a_case_failing_every_run_on_two_commits_in_a_row_is_broken_until_it_passes() {
        let mut rows = passes("T.A", 5, 100);
        rows.push(row("T.A", "b1", 200, false));
        rows.push(row("T.A", "b2", 201, false));
        let s = score(rows.clone());
        let c = &s.cases["T.A"].pooled;
        assert_eq!(c.verdict, Verdict::Broken);
        // the break is no flake evidence
        assert_eq!((c.f, c.unproven), (0, 2));
        // fixed: a pass after it, and the break is still not evidence
        rows.push(row("T.A", "fixed", 300, true));
        let s = score(rows);
        let c = &s.cases["T.A"].pooled;
        assert_eq!((c.f, c.unproven), (0, 2));
        assert_ne!(c.verdict, Verdict::Broken);
    }

    #[test]
    fn two_unrelated_branch_reds_are_not_a_break_and_a_main_break_outlives_branch_greens() {
        let mut rows = passes("T.A", 20, 100);
        for (i, b) in ["a", "b"].iter().enumerate() {
            let mut r = row("T.A", &format!("br-{b}"), 300 + i as i64, false);
            r.branch = format!("agent-{b}");
            rows.push(r);
        }
        let c = score(rows).cases["T.A"].pooled.clone();
        assert_ne!(c.verdict, Verdict::Broken);
        assert_eq!((c.f, c.unproven), (0, 2));
        // a break on main stays broken though a branch passes after it
        let mut rows = passes("T.A", 20, 100);
        rows.push(row("T.A", "m1", 300, false));
        rows.push(row("T.A", "m2", 301, false));
        let mut ok = row("T.A", "br-ok", 302, true);
        ok.branch = "agent-ok".into();
        rows.push(ok);
        assert_eq!(score(rows).cases["T.A"].pooled.verdict, Verdict::Broken);
    }

    #[test]
    fn a_bats_gate_run_with_a_failed_case_is_red() {
        let mut red = row("t.bats", "X", 10, false);
        red.source = "report".into();
        let mut green = row("t.bats", "X", 20, true);
        green.source = "report".into();
        assert_eq!(score(vec![red, green]).false_red.false_red, 1);
    }

    #[test]
    fn a_signature_with_no_regex_is_refused_not_read_as_matching_everything() {
        let e = Causes::parse(
            r#"{"causes": [{"name": "load", "signatures": [{"pattern": "Timed out"}]}]}"#,
            Path::new("c.json"),
        )
        .unwrap_err();
        assert!(e.contains("no regex"), "{e}");
    }

    #[test]
    fn each_arm_is_scored_apart_and_pooled() {
        let mut rows = passes("T.A", 12, 100);
        let mut slow = row("T.A", "slow1", 400, false);
        slow.frame_ms = "250".into();
        let mut slow_pass = row("T.A", "slow1", 401, true);
        slow_pass.frame_ms = "250".into();
        rows.extend([slow, slow_pass]);
        let s = score(rows);
        let case = &s.cases["T.A"];
        assert_eq!(case.arms["normal"].verdict, Verdict::Thin);
        assert_eq!((case.arms["normal"].n, case.arms["normal"].f), (12, 0));
        assert_eq!(
            (case.arms["frame_ms=250"].n, case.arms["frame_ms=250"].f),
            (2, 1)
        );
        assert_eq!(case.arms["frame_ms=250"].verdict, Verdict::Flaky);
        assert_eq!((case.pooled.n, case.pooled.f), (14, 1));
        let mut seeded = row("T.B", "x", 1, true);
        seeded.seed = "7".into();
        let mut repeat = row("T.B", "x", 2, true);
        repeat.role = "repeat".into();
        assert_eq!(arm_of(&seeded), "random-order");
        assert_eq!(arm_of(&repeat), "repeat");
    }

    fn table() -> Causes {
        Causes::parse(
            r#"{"policy": {"liftBound": {"value": 0.12}}, "causes": [
              {"name": "load", "signatures": [{"regex": "Timed out after \\S+s at (Host|Join)"}]},
              {"name": "clock", "arm": "frame_ms=250", "signatures": []},
              {"name": "isolation", "arm": "batch", "signatures": []}]}"#,
            Path::new("causes.json"),
        )
        .unwrap()
    }

    #[test]
    fn a_failure_takes_the_cause_its_message_matches_else_the_arm_that_names_one() {
        let t = table();
        let mut rows = passes("T.Load", 5, 100);
        let mut a = row("T.Load", "p100", 600, false);
        a.message =
            crate::display::Shown::note_lines("SetUp : Timed out after 20s at Host() waiting");
        rows.push(a);
        let mut slow = row("T.Slow", "s", 10, false);
        slow.frame_ms = "250".into();
        let slow_pass = {
            let mut r = row("T.Slow", "s", 11, true);
            r.frame_ms = "250".into();
            r
        };
        let mut batch = row("T.Batch", "b", 20, false);
        batch.role = "batch".into();
        let mut odd = row("T.Odd", "o", 30, false);
        odd.message = crate::display::Shown::note_lines("Expected 1 but was 2");
        let mut rows2 = vec![
            slow,
            slow_pass,
            batch,
            row("T.Batch", "b", 21, true),
            odd,
            row("T.Odd", "o", 31, true),
        ];
        rows.append(&mut rows2);
        let s = score_with(rows, Some(&t));
        assert_eq!(s.cases["T.Load"].cause_id.as_deref(), Some("load"));
        assert_eq!(s.cases["T.Slow"].cause_id.as_deref(), Some("clock"));
        assert_eq!(s.cases["T.Batch"].cause_id.as_deref(), Some("isolation"));
        assert_eq!(s.cases["T.Odd"].cause_id.as_deref(), Some("unclassified"));
        // a case with no flake evidence has no cause
        assert_eq!(
            score_with(passes("T.A", 3, 1), Some(&t)).cases["T.A"].cause_id,
            None
        );
        // the table's lift bound rules the verdict: 0 of 29 is stable at 12%
        let s = score_with(passes("T.A", 29, 1), Some(&t));
        assert_eq!(s.cases["T.A"].pooled.verdict, Verdict::Stable);
        assert_eq!(s.lift_bound, 0.12);
        // negative control: with no table no cause is named and the default bound holds
        let s = score(passes("T.A", 29, 1));
        assert_eq!(s.cases["T.A"].pooled.verdict, Verdict::Thin);
        assert_eq!(s.lift_bound_from, "default");
    }

    #[test]
    fn a_bad_signature_regex_is_refused() {
        let e = Causes::parse(
            r#"{"causes": [{"name": "x", "signatures": [{"regex": "("}]}]}"#,
            Path::new("c.json"),
        )
        .unwrap_err();
        assert!(e.contains("cause x"), "{e}");
    }

    #[test]
    fn a_class_takes_the_sum_and_the_worst_verdict_of_its_cases() {
        let mut rows = passes("T.A", 80, 100);
        rows.extend(passes("T.B", 3, 100));
        rows.push(row("T.B", "p100", 900, false));
        let s = score(rows);
        let c = &s.classes["C"];
        assert_eq!((c.cases, c.n, c.f), (2, 84, 1));
        assert_eq!(c.verdict, Verdict::Flaky);
        assert!((c.upper - wilson_upper(1, 84)).abs() < 1e-12);
    }

    #[test]
    fn a_red_gate_run_followed_by_a_green_on_the_same_commit_is_a_false_red() {
        // sha X: red, then green (a false red); sha Y: green; sha Z: red and never green (real)
        let rows = vec![
            row("T.A", "X", 10, false),
            row("T.A", "X", 20, true),
            row("T.A", "Y", 30, true),
            row("T.A", "Z", 40, false),
        ];
        let s = score(rows);
        assert_eq!(s.false_red.runs, 4);
        assert_eq!(s.false_red.false_red, 1);
        assert!((s.false_red.rate - 0.25).abs() < 1e-12);
        // negative control: a green then a red on one commit is not a false red
        let s = score(vec![row("T.A", "X", 10, true), row("T.A", "X", 20, false)]);
        assert_eq!(s.false_red.false_red, 0);
        // and a run outside the gate lane is in no count
        let mut full = row("T.A", "X", 10, false);
        full.lane = "full".into();
        assert_eq!(score(vec![full]).false_red.runs, 0);
    }

    #[test]
    fn a_later_green_that_never_ran_the_red_class_clears_nothing() {
        // Two branches' class runs on one commit, then a main run of other classes
        let in_class = |class: &str, at: i64, pass: bool| Row {
            class: class.into(),
            ..row(&format!("{class}.t"), "X", at, pass)
        };
        let s = score(vec![in_class("C", 10, false), in_class("D", 20, true)]);
        assert_eq!((s.false_red.runs, s.false_red.false_red), (2, 0));
        // negative control: the same later green with the red class in it clears it
        let mut sc = Scorer::new(Opts::default());
        sc.add_run(vec![in_class("C", 10, false)]);
        sc.add_run(vec![in_class("C", 20, true), in_class("D", 20, true)]);
        assert_eq!(sc.finish("o/r", None, 0).false_red.false_red, 1);
        // a bats report's file is its class: a later green of another file clears nothing
        let bats = |file: &str, at: i64, pass: bool| Row {
            source: "report".into(),
            role: String::new(),
            ..in_class(file, at, pass)
        };
        let s = score(vec![bats("a.bats", 10, false), bats("b.bats", 20, true)]);
        assert_eq!(s.false_red.false_red, 0);
        let s = score(vec![bats("a.bats", 10, false), bats("a.bats", 20, true)]);
        assert_eq!(s.false_red.false_red, 1);
        // nor does a green of the same file in another tier
        let tiered = |tier: &str, at: i64, pass: bool| Row {
            tier: tier.into(),
            ..bats("a.bats", at, pass)
        };
        let s = score(vec![
            tiered("tmux-3.3", 10, false),
            tiered("tmux-3.5", 20, true),
        ]);
        assert_eq!(s.false_red.false_red, 0);
        // each red class may pass in its own later run, and one still red elsewhere does not matter
        let mut sc = Scorer::new(Opts::default());
        sc.add_run(vec![in_class("C", 10, false), in_class("D", 10, false)]);
        sc.add_run(vec![in_class("C", 20, true), in_class("E", 20, false)]);
        assert_eq!(
            sc.finish("o/r", None, 0).false_red.false_red,
            0,
            "D not re-run yet"
        );
        let mut sc = Scorer::new(Opts::default());
        sc.add_run(vec![in_class("C", 10, false), in_class("D", 10, false)]);
        sc.add_run(vec![in_class("C", 20, true), in_class("E", 20, false)]);
        sc.add_run(vec![in_class("D", 30, true)]);
        // run 1 is false (C passed in run 2, D in run 3); run 2's E never re-ran, so it is real
        assert_eq!(sc.finish("o/r", None, 0).false_red.false_red, 1);
    }

    #[test]
    fn a_green_started_beside_the_red_before_its_cases_began_clears_nothing() {
        // A fan-out of repeats, all started before any of them ran a case
        let ran_at = |at: i64, dir: &str, pass: bool| Row {
            dir: dir.into(),
            ..row("T.A", "X", at, pass)
        };
        // the red's case began at 00:02:00 (120 s); its sibling was started at 105
        let red = || ran_at(100, "19700101T000200Z-PlayMode", false);
        let s = score(vec![red(), ran_at(105, "19700101T000210Z-PlayMode", true)]);
        assert_eq!((s.false_red.runs, s.false_red.false_red), (2, 0));
        // negative control: a green started once the red's case had begun is a re-run
        let s = score(vec![red(), ran_at(120, "19700101T000500Z-PlayMode", true)]);
        assert_eq!(s.false_red.false_red, 1);
        // a red with no run folder stamp falls back to its start, as before
        let s = score(vec![ran_at(100, "", false), ran_at(105, "", true)]);
        assert_eq!(s.false_red.false_red, 1);
        // each red class has its own cut: C began at 120, D at 600, so a green of both started at
        // 300 re-ran C and not D, and the run is not cleared
        let in_class = |class: &str, at: i64, dir: &str, pass: bool| Row {
            class: class.into(),
            ..ran_at(at, dir, pass)
        };
        let mut sc = Scorer::new(Opts::default());
        sc.add_run(vec![
            in_class("C", 100, "19700101T000200Z-PlayMode", false),
            in_class("D", 100, "19700101T001000Z-PlayMode", false),
        ]);
        sc.add_run(vec![
            in_class("C", 300, "", true),
            in_class("D", 300, "", true),
        ]);
        assert_eq!(sc.finish("o/r", None, 0).false_red.false_red, 0);
        // a stamp before the run's start is clamped to it: a green started after the start clears
        let s = score(vec![
            ran_at(100, "19700101T000010Z-PlayMode", false),
            ran_at(105, "", true),
        ]);
        assert_eq!(s.false_red.false_red, 1);
        // a bats report's dir names its folder, not a stamp: the run's start is the cut
        let report = |at: i64, pass: bool| Row {
            source: "report".into(),
            role: String::new(),
            class: "a.bats".into(),
            ..ran_at(at, "files", pass)
        };
        assert_eq!(
            score(vec![report(100, false), report(105, true)])
                .false_red
                .false_red,
            1
        );
        assert_eq!(
            folder_began("20261202T010041Z-PlayMode"),
            Some(1_796_173_241)
        );
        assert_eq!(folder_began("files"), None);
    }

    #[test]
    fn the_false_red_window_counts_only_the_policy_days_against_the_budget() {
        // an old false red (day 1) and a recent one (day 9 of 10); the window is 7 days to day 10
        let day = 86_400;
        let rows = vec![
            row("T.A", "O", day, false),
            row("T.A", "O", day + 10, true),
            row("T.A", "N", 9 * day, false),
            row("T.A", "N", 9 * day + 10, true),
            row("T.A", "M", 9 * day + 20, true),
        ];
        let mut sc = Scorer::new(Opts::default());
        for r in rows {
            sc.add_run(vec![r]);
        }
        let s = sc.finish("o/r", None, 10 * day);
        assert_eq!((s.false_red.runs, s.false_red.false_red), (5, 2));
        let w = &s.false_red_window;
        assert_eq!((w.days, w.counts.runs, w.counts.false_red), (7, 3, 1));
        assert_eq!((w.budget, w.budget_from.as_str()), (0.005, "default"));
        assert!(w.over, "1 of 3 is over 0.5%");
        // the window names its false red and the class that went red in it, not the old one
        let named: Vec<_> = w
            .false_red_runs
            .iter()
            .map(|r| (r.run as i64, r.at, r.classes.join(",")))
            .collect();
        assert_eq!(named, [(9 * day, 9 * day, "/C".to_string())]);
        // negative control: no gate run in the window is never over
        let s = Scorer::new(Opts::default()).finish("o/r", None, 10 * day);
        assert!(!s.false_red_window.over);
        // the table's budget and window win over the defaults
        let t = Causes::parse(
            r#"{"causes": [], "policy": {"gateFalseRedBudget": {"value": 0.5, "windowDays": 2}}}"#,
            Path::new("t.json"),
        )
        .unwrap();
        let mut sc = Scorer::new(Opts::default());
        sc.add_run(vec![row("T.A", "N", 9 * day, false)]);
        sc.add_run(vec![row("T.A", "N", 9 * day + 10, true)]);
        let s = sc.finish("o/r", Some(&t), 10 * day);
        let w = &s.false_red_window;
        assert_eq!((w.days, w.budget, w.counts.false_red), (2, 0.5, 1));
        assert!(!w.over, "1 of 2 is exactly at a 50% budget, not over");
        assert_eq!(w.budget_from, "t.json");
    }

    #[test]
    fn the_window_and_the_class_filter_narrow_the_score() {
        let mut rows = passes("T.A", 5, 100);
        let mut other = row("T.B", "x", 102, true);
        other.class = "Other".into();
        rows.push(other);
        let mut s = Scorer::new(Opts {
            since: Some(102),
            until: Some(104),
            class: Some("C".into()),
            ..Default::default()
        });
        for r in rows {
            s.add_run(vec![r]);
        }
        let s = s.finish("o/r", None, 0);
        assert_eq!(s.cases.len(), 1);
        assert_eq!(s.cases["T.A"].pooled.n, 2, "runs 102 and 103 of class C");
    }

    #[test]
    fn the_ledger_files_are_read_and_a_mark_adds_nothing() {
        let d = std::env::temp_dir().join(format!("hub-flake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let repo = cases::repo_dir(&d, "o/r");
        std::fs::create_dir_all(&repo).unwrap();
        let mut text = format!("#{}\n", cases::COLUMNS.join("\t"));
        for r in passes("T.A", 3, 100) {
            text.push_str(&r.to_line());
            text.push('\n');
        }
        let gz = repo.join("100-1.tsv.gz");
        std::fs::write(repo.join("100-1.tsv"), text).unwrap();
        let ok = fleet_base::status(
            std::process::Command::new("gzip")
                .arg("-f")
                .arg(repo.join("100-1.tsv")),
        )
        .unwrap()
        .success();
        assert!(ok && gz.exists());
        // a mass-red run is a mark, never rows
        std::fs::write(repo.join("101-1.infra"), "9 of 20 classes failed\n").unwrap();
        let s = score_repo(&d, "o/r", Opts::default(), None, 7).unwrap();
        assert_eq!(s.runs_read, 1, "the mark is not a run with rows");
        assert_eq!(s.cases["T.A"].pooled.n, 3);
        assert_eq!(s.generated_at, 7);
        assert_eq!(repos(&d), ["o/r"]);
        assert_eq!(resolve_repo(&d, "R").unwrap(), "o/r");
        assert_eq!(resolve_repo(&d, "O/R").unwrap(), "o/r");
        // negative control: a typo and an owner with no ledger resolve to nothing, loudly
        assert!(resolve_repo(&d, "nobody").is_err());
        assert!(resolve_repo(&d, "o/typo").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
