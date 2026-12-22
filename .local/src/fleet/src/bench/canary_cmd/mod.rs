//! `fleet-bench canary`, native (plan P248): the weekly canary eval set and its scoring. The front
//! runs this verb itself (`main_with`); the bash entry no longer has one.
//!
//! - this file: the settings (each the entry's default, read here since the bash `: "${X:=...}"`
//!   defaults are never exported), the dispatch, list, verdict, dream, shepherd, ablate, release,
//!   the scorecard's two sections, and what fleet-triage asks through the store (canary-tasks,
//!   canary-retire, canary-source-why) until it is ported (P23);
//! - `tree`: start, score and verify, which move a checkout and run an oracle in it;
//! - `harvest_run`: the harvest pass, merged PRs that added their own tests turned into tasks;
//! - `matrix`: the task matrix of one harness.
//!
//! A message goes to stderr as the bash `say` wrote it, `fleet-bench: <text>`.
//!
//! The canary is a fixed eval set run weekly, so "the agents got better" reads apart from "the task
//! mix changed". A task is one merged PR as data in BENCH_CANARY_DIR/<id>.json: {id, project, pr,
//! base (the commit before it), merge, task (its row text), pts (its size on the board's #pts/ scale,
//! scored by the size rubric, .config/inbox-size/rubric.md; a score row never copies it), accept (the
//! oracle's test names), oracle: {paths, cmd}}. The oracle is the PR's own tests, laid over the
//! session's tree from merge, so a session can neither see nor edit what scores it. A cmd run from
//! tests/vendor (bats) needs the link start, score and verify lay (`tree::vendor`); by hand, link the
//! main checkout's tests/vendor first. A task with no merged PR (a known-answer fix at a pinned base)
//! has no merge and no paths: its oracle is a script from BENCH_CANARY_ORACLES piped into cmd's stdin
//! (`oracle.script`, the same guarantee), and verify proves it on the known answer, `oracle.answer:
//! {script, cmd}`, written into the tree in place of the merge. A score row in canary.jsonl is {epoch,
//! run, id, project, pr, session_id, harness, model, effort, pass (null: not run), rc, end_reason,
//! config, control (true only on a positive control run)}; every reader grades the rows first
//! (`kpi::graded`); cost, minutes, turns and tokens come from the session's outcome row by session_id,
//! never copied here. A lane is a harness, model and effort (null: the harness's own default): the
//! same tasks run under each, so lanes compare on equal work. A task may name its `stack` (else its
//! project's, by BENCH_MATRIX); its kind is its task text's prefix. The canary KPIs read the claude
//! lane alone (a row without harness is claude), one baseline week to week.

mod harvest_run;
mod matrix;
mod tree;

use super::native::conf;
use super::{canary as can, sample, sources_read};
use crate::queue;
use fleet_base::call::strs;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The cancel reason of a canary sent back to its lane; fleet-triage reads the same words from the
/// entry's CANARY_RELEASE_CANCEL (canary_known) until it is ported.
pub const RELEASE_CANCEL: &str = "canary: back to its lane";

const USAGE: &str = "usage: fleet-bench canary list [--by harness,model[,pts]] [--json] | verify [id...] | release <slug> --why <text> | start <id> | score <id> | verdict <run> [--json] | matrix [--harness h] [--days N] [--json] | ablate [--json] | shepherd [--days N] [--json] | dream [--days N] [--json] | harvest [--days N] [--dry-run] | section lanes|matrix";

pub(crate) fn say(m: &str) {
    eprintln!("fleet-bench: {m}");
}

/// The settings a canary verb reads, each from its variable else the entry's default.
#[derive(Default)]
pub(crate) struct Env {
    pub now: i64,
    /// FLEET_BENCH_DIR, else the bench store
    pub dir: PathBuf,
    /// the score rows, `<dir>/canary.jsonl`
    pub canary: PathBuf,
    pub tasks_dir: PathBuf,
    pub harvest_dir: PathBuf,
    pub harvest_log: PathBuf,
    pub harvest_cfg: PathBuf,
    pub oracles: PathBuf,
    pub queue: Queue,
    pub timeout: String,
    pub wrap: String,
    pub harness: String,
    pub model: String,
    pub run_log: String,
    pub config_repos: String,
    pub ablation: PathBuf,
    pub matrix: PathBuf,
    pub harnesses: PathBuf,
    pub kinds: PathBuf,
    pub project_map: PathBuf,
    pub outcomes_dir: PathBuf,
    pub tokens_dir: PathBuf,
    pub cost_file: PathBuf,
    pub passes: PathBuf,
    pub dream_trial: PathBuf,
    pub done_items: Vec<String>,
    pub pr_view: Vec<String>,
    pub item: String,
    pub name: String,
}

/// `${k:-d}`: the variable when it is set and not empty, else the default.
fn or(k: &str, d: impl FnOnce() -> String) -> String {
    std::env::var(k)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(d)
}

fn var(k: &str) -> String {
    or(k, String::new)
}

/// A command seam: the variable else `d`, split on whitespace as bash splits an unquoted word.
fn cmd_or(k: &str, d: &str) -> Vec<String> {
    or(k, || d.into())
        .split_whitespace()
        .map(String::from)
        .collect()
}

impl Env {
    pub fn from_env() -> Result<Env, String> {
        let home = agent_core::session::home();
        let h = |p: &str| home.join(p).to_string_lossy().into_owned();
        let dir = match var("FLEET_BENCH_DIR") {
            d if !d.is_empty() => PathBuf::from(d),
            _ => agent_core::store_write_dir!("bench").map_err(|e| e.to_string())?,
        };
        let tasks_dir = or("BENCH_CANARY_DIR", || h(".config/fleet-bench/canary"));
        Ok(Env {
            now: var("BENCH_NOW")
                .parse()
                .unwrap_or_else(|_| fleet_base::clock::now_f64() as i64),
            canary: dir.join("canary.jsonl"),
            harvest_dir: PathBuf::from(or("BENCH_CANARY_HARVEST_DIR", || {
                dir.join("canary-harvest").to_string_lossy().into_owned()
            })),
            harvest_log: dir.join("canary-harvest.jsonl"),
            oracles: or("BENCH_CANARY_ORACLES", || {
                format!("{tasks_dir}/../canary-oracles")
            })
            .into(),
            queue: Queue::from_env(),
            timeout: or("BENCH_CANARY_TIMEOUT", || "900".into()),
            wrap: var("BENCH_CANARY_WRAP"),
            harness: var("BENCH_CANARY_HARNESS"),
            model: var("BENCH_CANARY_MODEL"),
            run_log: var("BENCH_CANARY_RUN_LOG"),
            done_items: sources_read::words(&conf::get("BENCH_DONE_ITEMS_CMD")),
            pr_view: cmd_or("BENCH_PR_VIEW_CMD", "forge-pr view"),
            item: var("AGENT_QUEUE_ITEM"),
            name: or("AGENTCTL_NAME", || "fleet-bench".into()),
            tasks_dir: tasks_dir.into(),
            dir,
            ..Env::files(&h)
        })
    }

    /// The config files and stores the verbs read, each from its variable else its default.
    fn files(h: &dyn Fn(&str) -> String) -> Env {
        let state = or("XDG_STATE_HOME", || h(".local/state"));
        let pubr = or("DOTFILES", || h(".dotfiles"));
        let privr = or("DOTFILES_PRIVATE", || h(".dotfiles-private"));
        let path = |k: &str, rel: &str| PathBuf::from(or(k, || h(rel)));
        Env {
            harvest_cfg: path(
                "BENCH_CANARY_HARVEST",
                ".config/fleet-bench/canary-harvest.json",
            ),
            config_repos: or("BENCH_CANARY_CONFIG_REPOS", || format!("{pubr}:{privr}")),
            ablation: path(
                "BENCH_CANARY_ABLATION",
                ".config/fleet-bench/canary-ablation",
            ),
            matrix: path("BENCH_MATRIX", ".config/fleet-bench/matrix.json"),
            harnesses: path("BENCH_HARNESSES", ".config/agentctl/harnesses.json"),
            kinds: or("BENCH_KINDS", || {
                or("DISPATCH_KINDS", || h(".config/fleet-dispatch/kinds.json"))
            })
            .into(),
            project_map: or("BENCH_PROJECT_MAP", || {
                project_map::map_path().to_string_lossy().into_owned()
            })
            .into(),
            outcomes_dir: agent_core::store::env_dir("BENCH_OUTCOMES_DIR", "outcomes"),
            tokens_dir: agent_core::store::env_dir("BENCH_TOKENS_DIR", "token-usage"),
            cost_file: or("BENCH_FLEET_COST_FILE", || {
                format!("{state}/fleet/fleet-cost.json")
            })
            .into(),
            passes: agent_core::store::env_dir("FLEET_SHEPHERD_DIR", "shepherd").join("passes.tsv"),
            dream_trial: match var("DREAM_TRIAL_FILE") {
                f if !f.is_empty() => f.into(),
                _ => agent_core::store::path("dreams").join("trial.tsv"),
            },
            ..Env::default()
        }
    }

    /// The week a run is scored in, as `date +%Gw%V` prints it.
    pub fn week(&self) -> String {
        fleet_base::clock::local_iso_week(self.now)
    }

    /// kpi_canary: the score rows, none when the file is empty or missing.
    fn scores(&self) -> Result<Vec<Value>, String> {
        sample::rows(&self.canary)
    }

    /// The score file the store's kpi ops read: the rows, or /dev/null with none.
    fn scores_file(&self) -> PathBuf {
        match std::fs::metadata(&self.canary) {
            Ok(m) if m.len() > 0 => self.canary.clone(),
            _ => PathBuf::from("/dev/null"),
        }
    }

    /// The tasks by id, or every one; why not, said.
    fn tasks(&self, ids: &[String]) -> Result<Vec<Value>, String> {
        let files = task_files(&self.tasks_dir, &self.harvest_dir, ids)?;
        read_tasks(&files).map_err(|(_, e)| e)
    }

    /// canary_repo_mapped: the first checkout the project map names for `project` that is a directory.
    fn repo_mapped(&self, project: &str) -> Option<PathBuf> {
        let map = json::parse(&std::fs::read_to_string(&self.project_map).ok()?)?;
        let Value::Obj(paths) = map.at("paths") else {
            return None;
        };
        let (dir, _) = paths.iter().find(|(_, p)| p.as_str() == Some(project))?;
        Path::new(dir).is_dir().then(|| PathBuf::from(dir))
    }

    /// The proof record of a pass (report_outcome).
    fn report(&self, verdict: &str, words: &str) {
        crate::proof::outcome(
            &crate::proof::Env::from_env(),
            &self.name,
            verdict,
            words,
            &[],
        );
    }
}

/// The queue the canary reads and cancels its runs in: this crate's own, or the program
/// BENCH_CANARY_QUEUE_CMD names.
#[derive(Default)]
pub(crate) enum Queue {
    #[default]
    Own,
    Cmd(Vec<String>),
}

impl Queue {
    pub(crate) fn from_env() -> Queue {
        match cmd_or("BENCH_CANARY_QUEUE_CMD", "") {
            words if words.is_empty() => Queue::Own,
            words => Queue::Cmd(words),
        }
    }

    /// The item `show <slug> --json` prints; none when there is none.
    fn item(&self, slug: &str) -> Option<String> {
        self.read(&["show", slug, "--json"])
    }

    /// A read verb's stdout; none when it fails.
    fn read(&self, args: &[&str]) -> Option<String> {
        match self {
            Queue::Own => queue::hub::run(&strs(args))?.ok(),
            Queue::Cmd(words) => stdout_ok(cmd(words, args)),
        }
    }

    /// Cancel `slug`; Err with all the queue said when it does not.
    fn cancel(&self, slug: &str, why: &str) -> Result<(), String> {
        let args = ["drop", slug, "--why", why];
        let (ok, said) = match self {
            Queue::Own => {
                let r = queue::TOOL.call(&args).run_both();
                (r.rc == 0, r.out)
            }
            Queue::Cmd(words) => match output(cmd(words, &args)) {
                Some(o) => (
                    o.status.success(),
                    String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned(),
                ),
                None => (false, String::new()),
            },
        };
        if ok {
            Ok(())
        } else {
            Err(said)
        }
    }
}

/// A command line split into words, with `args` after them; none for an empty line.
pub(crate) fn cmd(line: &[String], args: &[&str]) -> Option<Command> {
    let (first, rest) = line.split_first()?;
    let mut c = Command::new(first);
    c.args(rest).args(args);
    Some(c)
}

/// A command's output with its stdin closed; none when it could not start.
fn output(c: Option<Command>) -> Option<Output> {
    let mut c = c?;
    fleet_base::output(c.stdin(Stdio::null())).ok()
}

/// stdout of a command that exited 0, lossy.
fn stdout_ok(c: Option<Command>) -> Option<String> {
    output(c)
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// canary_tasks' files: each id's file, the hand-made set's first, else every `*.json` of the set
/// and the harvested set, in name order.
pub(crate) fn task_files(
    dir: &Path,
    harvest: &Path,
    ids: &[String],
) -> Result<Vec<PathBuf>, String> {
    let mut dirs = vec![dir];
    if harvest.is_dir() {
        dirs.push(harvest);
    }
    if ids.is_empty() {
        let mut out = Vec::new();
        for d in &dirs {
            let Ok(rd) = std::fs::read_dir(d) else {
                continue;
            };
            let is_task = |p: &PathBuf| {
                let n = p.file_name().map(|n| n.to_string_lossy());
                n.is_some_and(|n| n.ends_with(".json") && !n.starts_with('.'))
            };
            let mut fs: Vec<PathBuf> = rd
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(is_task)
                .collect();
            fs.sort();
            out.extend(fs);
        }
        return Ok(out);
    }
    let list = dirs
        .iter()
        .map(|d| d.display().to_string())
        .collect::<Vec<_>>()
        .join(" ");
    ids.iter()
        .map(|id| {
            [dir, harvest]
                .iter()
                .filter(|d| !d.as_os_str().is_empty())
                .map(|d| d.join(format!("{id}.json")))
                .find(|f| f.is_file())
                .ok_or_else(|| format!("canary: no task {id} in {list}"))
        })
        .collect()
}

/// Each file's tasks, in order; a file with none, or one that cannot be read, does not parse or that
/// the check cannot index, is no task, which ends the read with the tasks read before it.
pub(crate) fn read_tasks(files: &[PathBuf]) -> Result<Vec<Value>, (Vec<Value>, String)> {
    let mut out = Vec::new();
    for f in files {
        let before = out.len();
        let read = crate::outcomes::read(f).ok().is_some_and(|text| {
            json::stream(&text).all(|r| match r.map(|(v, _)| (can::task_ok(&v), v)) {
                Ok((Ok(true), v)) => {
                    out.push(v);
                    true
                }
                Ok((Ok(false), _)) => true,
                _ => false,
            })
        });
        if !read || out.len() == before {
            let e = format!("canary: {} is not a task (id, project, base, merge or oracle.script with oracle.answer, task, pts, oracle.paths, oracle.cmd)", f.display());
            return Err((out, e));
        }
    }
    Ok(out)
}

/// The verb: `fleet-bench canary <sub> ...`, its exit code.
pub fn verb(args: &[String]) -> i32 {
    let sub = args.first().map_or("", String::as_str);
    let rest = args.get(1..).unwrap_or(&[]);
    if !SUBS.contains(&sub) {
        say(USAGE);
        return 2;
    }
    let env = match Env::from_env() {
        Ok(e) => e,
        Err(e) => {
            say(&e);
            return 2;
        }
    };
    match sub {
        "list" => list(&env, rest),
        "shepherd" | "dream" | "verdict" | "ablate" => store_op(&env, sub, rest),
        "verify" => tree::verify(&env, rest),
        "start" => tree::start(&env, rest),
        "score" => tree::score(&env, rest),
        "release" => release(&env, rest),
        "matrix" => matrix::verb(&env, rest),
        "harvest" => harvest_run::verb(&env, rest),
        _ => section(&env, rest),
    }
}

const SUBS: [&str; 12] = [
    "list", "shepherd", "dream", "verify", "release", "start", "score", "verdict", "matrix",
    "ablate", "harvest", "section",
];

/// dream, shepherd, ablate and verdict are the store's ops, the verb's words after `--`.
fn store_op(env: &Env, sub: &str, rest: &[String]) -> i32 {
    let now = env.now.to_string();
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let head: Vec<String> = match sub {
        "shepherd" => vec![
            "canary-shepherd".into(),
            "--passes".into(),
            path(&env.passes),
            "--now".into(),
            now,
        ],
        "dream" => vec![
            "canary-dream".into(),
            "--trial".into(),
            path(&env.dream_trial),
            "--tokens-dir".into(),
            path(&env.tokens_dir),
            "--live".into(),
            path(&env.cost_file),
            "--now".into(),
            now,
        ],
        "verdict" => vec![
            "canary-verdict".into(),
            "--canary".into(),
            path(&env.canary),
            "--logs".into(),
            path(&env.dir.join("canary")),
        ],
        _ => vec![
            "canary-ablate".into(),
            "--ablation".into(),
            path(&env.ablation),
            "--canary".into(),
            path(&env.scores_file()),
        ],
    };
    let mut all = head;
    all.push("--".into());
    all.extend(rest.iter().cloned());
    super::cli::run(&all)
}

/// canary list [--by harness,model[,pts]] [--json]: each task with its newest score, or one row per
/// lane (and with pts, per lane and task size).
fn list(env: &Env, args: &[String]) -> i32 {
    let (mut by, mut json) = (String::new(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--by" => match it.next() {
                Some(b) if !b.is_empty() => by = b.clone(),
                _ => {
                    say("canary list: --by needs harness,model");
                    return 2;
                }
            },
            "--json" => json = true,
            _ => {
                say("usage: fleet-bench canary list [--by harness,model[,pts]] [--json]");
                return 2;
            }
        }
    }
    let line: fn(&Value) -> String = match by.as_str() {
        "" => can::task_line,
        "harness,model" | "harness,model,pts" => can::lane_line,
        _ => {
            say("canary list: --by takes harness,model or harness,model,pts");
            return 2;
        }
    };
    let rows = if by.is_empty() {
        env.tasks(&[]).map_err(|e| (e, 2)).and_then(|t| {
            env.scores()
                .map(|k| can::task_list(&t, k))
                .map_err(|e| (e, 1))
        })
    } else {
        lane_rows(env, by.ends_with(",pts"))
    };
    match rows {
        Ok(rows) => {
            print!("{}", form(&rows, json, line));
            0
        }
        Err((e, code)) => {
            say(&e);
            code
        }
    }
}

/// Rows as one compact line each, or each row's text line.
fn form(rows: &[Value], json: bool, line: fn(&Value) -> String) -> String {
    rows.iter()
        .map(|r| {
            if json {
                r.to_json() + "\n"
            } else {
                line(r) + "\n"
            }
        })
        .collect()
}

/// canary_lanes: one row per lane over every score, joined to the newest outcome of each session it
/// names; with `pts`, per lane and task size. The error carries its exit code.
fn lane_rows(env: &Env, pts: bool) -> Result<Vec<Value>, (String, i32)> {
    let tasks = match pts {
        true => Some(env.tasks(&[]).map_err(|e| (e, 2))?),
        false => None,
    };
    let read = |e: String| (e, 1);
    let scores = env.scores_file();
    let ids = crate::outcomes::ids(&scores).map_err(read)?;
    let files = crate::outcomes::files(&env.outcomes_dir).map_err(read)?;
    let os = crate::outcomes::newest(&files, Some(&ids))
        .map_err(read)?
        .values()
        .map(|t| json::parse(t).ok_or_else(|| (format!("an outcome row is no JSON: {t}"), 1)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(can::lanes(
        env.scores().map_err(read)?,
        &os,
        tasks.as_deref(),
    ))
}

const LANES_NOTE: &str = "Every lane that scored on the fixed canary set (`fleet-bench canary list --by harness,model`). Same is the tasks a lane shares with the claude lane, and its pass rate beside claude's on just those: the like-for-like number a lane graduates on. Not run is the runs whose session ended outside the model (a provider refusal, a limit, a cut, the timeout), kept out of every other column. Instrument is the runs the instrument, not the model, decided: a runner not found (rc 127), an oracle that could not be laid or run (rc 98), or a run in a week whose positive control failed (the claude baseline on a 1-point known-answer task); they count in no rate. Each rate shows its Wilson 95% interval and n (runs for Pass; tasks for the same-task rates, which weigh each task one, so their interval treats a task as one trial at its mean pass rate: an approximation, and wide on a few tasks). Vs claude ranks a lane against claude on the same tasks only when the intervals do not overlap (above, below); overlap is no rank. Minutes, turns, cost and tokens are per run, from the session's outcome row.";

const MATRIX_NOTE: &str = "Codex on every kind by stack, then each run mode (`fleet-bench canary matrix`, from `~/.config/fleet-bench/matrix.json`, a private file for its project names). P proven, F failing, X excluded, - no work on any harness in 30 days, . empty; n/m is passes of runs, from canary scores and Codex items.";

/// canary section lanes|matrix: the scorecard's canary lanes table or codex task matrix, with its
/// heading and note; a read that fails is a `?` line, never a failed scorecard.
fn section(env: &Env, args: &[String]) -> i32 {
    let body = match args.first().map(String::as_str) {
        Some("lanes") if args.len() == 1 => {
            let rows = match lane_rows(env, false) {
                Ok(r) => r,
                Err(_) => {
                    println!("## Canary lanes\n\n{LANES_NOTE}\n\n- canary lanes: ? (scores or outcomes unreadable)");
                    return 0;
                }
            };
            let table: String = rows.iter().map(|r| can::lane_table_row(r) + "\n").collect();
            if table.is_empty() {
                "- canary lanes: no scores yet\n".to_string()
            } else {
                format!("| Lane | Runs | Not run | Instrument | Tasks | Pass | Same | Pass on same | Claude on same | Vs claude | Min | Turns | Cost | Tokens |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n{table}")
            }
        }
        Some("matrix") if args.len() == 1 => {
            let md = matrix::build(env, "codex", 30).map(|m| super::kpi::matrix_md(&m));
            print!("## Task matrix\n\n{MATRIX_NOTE}\n\n");
            match md {
                Ok(t) => print!("{t}"),
                Err(_) => println!("- task matrix: ? (matrix, scores or items unreadable)"),
            }
            return 0;
        }
        _ => {
            say("usage: fleet-bench canary section lanes|matrix");
            return 2;
        }
    };
    print!("## Canary lanes\n\n{LANES_NOTE}\n\n{body}");
    0
}

/// canary release <slug> --why <text>: one queued canary item cancelled with RELEASE_CANCEL, so its
/// lane queues it again in its week; 2 on a bad call, 1 when it is no queued canary or the cancel fails.
fn release(env: &Env, args: &[String]) -> i32 {
    let usage = || {
        say("usage: fleet-bench canary release <slug> --why <text>");
        2
    };
    let Some(slug) = args
        .first()
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
    else {
        return usage();
    };
    let mut why = String::new();
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--why" => match it.next() {
                Some(w) if !w.is_empty() => why = w.clone(),
                _ => {
                    say("canary release: --why needs a reason");
                    return 2;
                }
            },
            _ => return usage(),
        }
    }
    if why.is_empty() {
        say("canary release: --why <text> says what holds it");
        return 2;
    }
    let Some(it) = env.queue.item(slug) else {
        say(&format!("canary release: no queue item {slug}"));
        return 1;
    };
    let canary = json::parse(&it).is_some_and(|v| {
        v.at("from").as_str() == Some("canary") && v.at("state").as_str() == Some("queued")
    });
    if !canary {
        say(&format!("canary release: {slug} is no queued canary item"));
        return 1;
    }
    let why = format!("{RELEASE_CANCEL}: {why}");
    if let Err(said) = env.queue.cancel(slug, &why) {
        eprint!("{said}");
        say(&format!("canary release: could not cancel {slug}"));
        return 1;
    }
    0
}

/// canary_retire: each queued canary item of an earlier week than `week` (none under an ablation
/// context, whose cell holds across weeks) cancelled; false when the queue is unreadable or a cancel
/// fails, each said.
pub(crate) fn retire(queue: &Queue, week: &str) -> bool {
    let Some(items) = queue.read(&["list", "--json", "--state", "queued"]) else {
        say("canary: the queue is unreadable, so no earlier week's run is retired");
        return false;
    };
    let title = fleet_base::ere::Ere::new("^check\\(canary\\): [^ ]+ ([0-9]{4}w[0-9]{2})( |$)");
    let (mut ok, mut n) = (true, 0);
    let why = format!("canary: superseded by the {week} set");
    for v in json::values(&items) {
        let none = Value::Str(String::new());
        let t = v.at("title").as_str().unwrap_or("");
        let old = v.at("from").as_str() == Some("canary")
            && matches!(v.or("context", &none), Value::Str(c) if c.is_empty())
            && title.captures(t).is_some()
            && title.group(t, 1).as_str() < week;
        let Some(slug) = v.at("slug").as_str().filter(|s| old && !s.is_empty()) else {
            continue;
        };
        match queue.cancel(slug, &why) {
            Ok(()) => n += 1,
            Err(said) => {
                let last = said
                    .trim_end_matches('\n')
                    .rsplit('\n')
                    .next()
                    .unwrap_or("");
                say(&format!("canary: could not cancel {slug}: {last}"));
                ok = false;
            }
        }
    }
    if n > 0 {
        say(&format!(
            "canary: retired {n} queued item(s) of an earlier week than {week}"
        ));
    }
    ok
}

/// canary_source_why: why the harness's source takes no canary of `model` now (no source in the
/// harness map, a provider hold in `holds`, or no room for the source or the model's route), or none
/// when it does.
pub(crate) fn source_why(
    harnesses: &Path,
    room: &[String],
    holds: &Value,
    h: &str,
    model: &str,
) -> Option<String> {
    let map = std::fs::read_to_string(harnesses)
        .ok()
        .and_then(|t| json::parse(&t));
    let x = map
        .as_ref()
        .map(|m| m.at("harnesses").at(h).clone())
        .unwrap_or(Value::Null);
    let text = |v: &Value| match v {
        Value::Null => String::new(),
        Value::Str(s) => s.clone(),
        v => v.to_json(),
    };
    let src = text(x.at("source"));
    if src.is_empty() {
        return Some(format!("{h} has no source in {}", harnesses.display()));
    }
    let mut route = text(x.at("models").at(model));
    let launcher = x.at("launcher").as_str().unwrap_or(h);
    if launcher == "opencode" {
        if let Some(i) = route.find('/') {
            route = route[i + 1..].to_string();
        }
    }
    if let Some(why) = holds.get(&src).filter(|w| w.truthy()) {
        return Some(format!("{src}: {}", text(why)));
    }
    let mut args = vec!["--source", src.as_str()];
    if !route.is_empty() {
        args.extend(["--model", route.as_str()]);
    }
    match output(cmd(room, &args)) {
        Some(o) if o.status.success() => None,
        o => {
            let said = o
                .map(|o| String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned())
                .unwrap_or_default();
            let said = said.trim_end_matches('\n');
            Some(match said.is_empty() {
                true => format!("{src} has no room"),
                false => said.to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn task_files_take_the_hand_made_set_first_and_name_a_missing_id() {
        let s = Scratch::new("tasks");
        let (d, h) = (s.0.join("canary"), s.0.join("harvest"));
        write(&d.join("a.json"), "{}");
        write(&h.join("a.json"), "{}");
        write(&h.join("b.json"), "{}");
        write(&d.join(".x.json"), "{}");
        let ids = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            task_files(&d, &h, &ids(&["a"])).unwrap(),
            vec![d.join("a.json")]
        );
        assert_eq!(
            task_files(&d, &h, &ids(&["b"])).unwrap(),
            vec![h.join("b.json")]
        );
        assert_eq!(
            task_files(&d, &h, &[]).unwrap(),
            vec![d.join("a.json"), h.join("a.json"), h.join("b.json")]
        );
        let e = task_files(&d, &h, &ids(&["c"])).unwrap_err();
        assert_eq!(
            e,
            format!("canary: no task c in {} {}", d.display(), h.display())
        );
    }

    #[test]
    fn a_source_with_no_entry_a_hold_or_no_room_takes_no_canary() {
        let s = Scratch::new("why");
        let f = s.0.join("h.json");
        write(
            &f,
            r#"{"harnesses":{"oc":{"source":"zen","launcher":"opencode","models":{"m":"zen/big"}},"cl":{"source":"max"}}}"#,
        );
        let room = |c: &str| vec!["sh".to_string(), "-c".into(), c.into(), "room".into()];
        let none = Value::Null;
        assert_eq!(
            source_why(&f, &room("exit 0"), &none, "x", "m").unwrap(),
            format!("x has no source in {}", f.display())
        );
        let holds = json::parse(r#"{"max":"refused at 10:00"}"#).unwrap();
        assert_eq!(
            source_why(&f, &room("exit 0"), &holds, "cl", "").unwrap(),
            "max: refused at 10:00"
        );
        assert_eq!(source_why(&f, &room("exit 0"), &none, "cl", ""), None);
        assert_eq!(
            source_why(&f, &room("exit 1"), &none, "cl", "").unwrap(),
            "max has no room"
        );
        // the route loses its provider prefix under opencode, and the room command is asked for it
        assert_eq!(
            source_why(&f, &room("echo \"$*\"; exit 1"), &none, "oc", "m").unwrap(),
            "--source zen --model big"
        );
    }
}
