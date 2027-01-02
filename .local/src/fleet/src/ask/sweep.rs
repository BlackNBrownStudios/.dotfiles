//! ask-sweep: the catch for work that fell off, a runner four times a day. A session files what did
//! not land when it winds down; this finds what still slipped past that.
//!
//! Plans are not swept: an approved plan its session left is fleet-dispatch reap's (reconcile_plans),
//! which files its phases as their own rows (ar-5605).
//! Asks: the human's messages from quiet sessions in every repo with a board and no client (the
//! registry's board and inherited client), grouped by board, one model call per board that has new
//! ones, matched against that board's open rows and its repos' merged PRs. A live session is left to
//! its own wind-down. Each transcript keeps a watermark in since/<board>, moved only when its board's
//! call succeeds, so a failed board is asked again and an idle one costs no call. It never closes a
//! row, and files at most ASK_SWEEP_MAX rows a run.

use crate::ask::sys::{run, Opt};
use crate::{proof, schedules};
use agent_core::forge::remote::{self, Hosts};
use agent_core::paths::files_named;
use agent_core::scratch::RunDir;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const USAGE: &str = "\
# ask-sweep: the catch for work that fell off, a runner four times a day. A session files what did
# not land when it winds down; this finds what still slipped past that.
#
#   ask-sweep run [--dry-run]   file rows for missed asks
";
/// A message older than this is never read.
const LOOKBACK_MIN: u64 = 2880; // mechanism: two days, the oldest ask still worth a row
/// The lines read for a transcript's cwd.
const CWD_LINES: usize = 50; // mechanism: the cwd is on the first few records
/// A message's head kept for the model.
const MSG_CHARS: usize = 800; // mechanism: enough to quote, short enough for one prompt
const OPEN_ROW_CHARS: usize = 90; // mechanism: a row's head names it
const QUOTE_CHARS: usize = 80; // mechanism: the quote names its message, the row holds it
const ROW_CHARS: usize = 150; // mechanism: one board row line
const START: &str = "ASK-SWEEP-START";
const END: &str = "ASK-SWEEP-END";
/// The exit of a model call stopped at its budget (EX_TEMPFAIL), and of a run that it stopped.
const EX_BUDGET: i32 = 75; // mechanism: agentctl-run's budget stop

fn say(s: &str) {
    eprintln!("ask-sweep: {s}");
}

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| d.to_string())
}

fn env_num<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(d)
}

/// One human message: the transcript it is in, its timestamp, its text's head as a JSON string.
#[derive(Clone, Debug, PartialEq)]
struct Msg {
    file: String,
    ts: String,
    text: String,
}

/// One line of the model's answer block.
#[derive(Debug, PartialEq)]
struct Answer {
    row: String,
    quote: String,
    tier: u8,
    size: char,
    human_only: bool,
}

struct Sweep {
    dir: PathBuf,
    transcripts: PathBuf,
    max: usize,
    msg_bytes: usize,
    quiet_min: u64,
    cmd: Vec<String>,
    dry: bool,
    filed: usize,
    over: usize,
    asked: usize,
    fault: bool,
    stopped: bool,
    read: usize,
    unread: usize,
    msgs: usize,
    no_board: BTreeSet<String>,
    whys: Vec<String>,
    types: Option<String>,
}

pub fn main(args: &[String]) -> i32 {
    let dir = match std::env::var("ASK_SWEEP_DIR")
        .ok()
        .filter(|v| !v.is_empty())
    {
        Some(d) => PathBuf::from(d),
        None => match agent_core::store_write_dir!("ask-sweep") {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{e:#}");
                return 2;
            }
        },
    };
    match args.first().map(String::as_str) {
        Some("run") => cmd_run(dir, &args[1..]),
        _ => {
            eprint!("{USAGE}");
            2
        }
    }
}

fn cmd_run(dir: PathBuf, args: &[String]) -> i32 {
    let mut dry = false;
    for a in args {
        if a == "--dry-run" {
            dry = true;
        } else {
            say(&format!("unknown argument: {a}"));
            return 2;
        }
    }
    let mut s = Sweep::new(dir, dry);
    let name = env_or("AGENTCTL_NAME", "ask-sweep");
    let _ = fs::create_dir_all(&s.dir);
    let mut rc = if s.sweep_asks() { 0 } else { 1 };
    // Transcripts found and none readable is no read at all, not a quiet one.
    if s.read == 0 && s.unread > 0 {
        s.fail(
            "no transcript was readable",
            &format!("{} transcripts, none readable", s.unread),
        );
    }
    if s.fault {
        rc = 1;
    }
    let summary = format!(
        "read {} transcripts ({} unreadable, {} new messages), asked {} boards, filed {}, over the cap {}, {} projects with no board",
        s.read, s.unread, s.msgs, s.asked, s.filed, s.over, s.no_board.len()
    );
    say(&summary);
    if s.dry {
        return rc;
    }
    let (verdict, rc, summary) = verdict_of(&s, rc, summary);
    proof::report(&proof::Env::from_env(), &name, verdict, &summary, &s.whys);
    rc
}

/// The outcome verdict, exit and summary line of a run that exited `rc` so far.
fn verdict_of(s: &Sweep, rc: i32, summary: String) -> (&'static str, i32, String) {
    // One branch per verdict, the worst first, as proof::Watch::verdict picks.
    if s.fault {
        ("FAILED", rc, summary)
    } else if rc != 0 && s.stopped {
        // A budget stop alone is the cap holding, not a fault; the watermarks resume it next run.
        // "budget: " is what agentctl-briefing reads on the last outcome line.
        ("BLOCKED", EX_BUDGET, format!("budget: {summary}"))
    } else if rc != 0 {
        ("BLOCKED", rc, summary)
    } else if s.filed > 0 {
        ("WORKED", rc, summary)
    } else {
        ("NOOP", rc, summary)
    }
}

impl Sweep {
    /// A run's settings, read from the environment, and its counts at zero.
    fn new(dir: PathBuf, dry: bool) -> Sweep {
        let home = agent_core::session::home();
        Sweep {
            dir,
            transcripts: PathBuf::from(env_or(
                "ASK_SWEEP_TRANSCRIPTS",
                &home.join(".claude/projects").to_string_lossy(),
            )),
            max: env_num("ASK_SWEEP_MAX", 15),
            msg_bytes: env_num("ASK_SWEEP_MSG_BYTES", 70000),
            quiet_min: env_num("ASK_SWEEP_QUIET_MIN", 60),
            cmd: env_or("ASK_SWEEP_CMD", "agentctl-run --agent ask-sweep")
                .split_whitespace()
                .map(String::from)
                .collect(),
            dry,
            filed: 0,
            over: 0,
            asked: 0,
            fault: false,
            stopped: false,
            read: 0,
            unread: 0,
            msgs: 0,
            no_board: BTreeSet::new(),
            whys: Vec::new(),
            types: None,
        }
    }
}

impl Sweep {
    /// Say `msg`, keep `why` for the outcome line, and mark the run FAILED.
    fn fail(&mut self, msg: &str, why: &str) {
        self.fault = true;
        say(msg);
        self.why(why);
    }

    fn why(&mut self, why: &str) {
        if !why.is_empty() && !self.whys.iter().any(|w| w == why) {
            self.whys.push(why.to_string());
        }
    }

    fn sweep_asks(&mut self) -> bool {
        let mut by: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
        for (board, repo, file) in self.transcripts() {
            if fs::File::open(&file).is_err() {
                self.unread += 1;
                continue;
            }
            self.read += 1;
            let e = by.entry(board).or_default();
            e.0.insert(file);
            e.1.insert(repo);
        }
        let mut ok = true;
        for (board, (files, repos)) in by {
            let files: Vec<String> = files.into_iter().collect();
            let repos: Vec<String> = repos.into_iter().collect();
            ok &= self.sweep_board(&board, &repos, &files);
        }
        ok
    }

    /// Whether `f` is a transcript a sweep reads: quiet, and written inside the lookback.
    fn quiet(&self, f: &Path, now: SystemTime) -> bool {
        if !f
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with(".jsonl"))
        {
            return false;
        }
        let Ok(m) = fs::symlink_metadata(f).and_then(|m| m.modified()) else {
            return false;
        };
        let age = now.duration_since(m).map_or(0.0, |d| d.as_secs_f64());
        age > (self.quiet_min * 60) as f64 && age < (LOOKBACK_MIN * 60) as f64
    }

    /// (board, checkout, file) for each quiet transcript written inside the lookback, in a repo with
    /// a board and no client. A session's cwd names its project, read once a dir from the first of
    /// its quiet transcripts that has one; the checkout is where that project's merged PRs are
    /// listed ("-" for none). A dir where none has a cwd counts them all as unreadable.
    fn transcripts(&mut self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        if !self.transcripts.is_dir() {
            let d = self.transcripts.display().to_string();
            self.fail(&format!("no transcripts dir: {d}"), "no transcripts dir");
            return out;
        }
        let now = SystemTime::now();
        let reg = project_map::cached();
        for d in files_named(&self.transcripts, |_| true) {
            if !fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let ws: Vec<PathBuf> = files_named(&d, |_| true)
                .into_iter()
                .filter(|f| self.quiet(f, now))
                .collect();
            if ws.is_empty() {
                continue;
            }
            let Some(cwd) = ws.iter().find_map(|f| cwd_of(f)) else {
                self.unread += ws.len();
                continue;
            };
            let p = project_map::project_for_path(&cwd);
            let Some(reg) = reg.as_deref() else {
                self.no_board.insert(p);
                continue;
            };
            if !inherited(reg, &p, "client").is_empty() {
                continue;
            }
            let Some(b) = reg.board(&p) else {
                self.no_board.insert(p);
                continue;
            };
            let r = reg.repo_path(&p).filter(|r| !r.is_empty()).unwrap_or("-");
            for f in &ws {
                out.push((b.clone(), r.to_string(), f.to_string_lossy().into_owned()));
            }
        }
        out
    }

    /// One model call over the board's new messages; files its rows and moves the watermarks only
    /// when the call answered. False when the board was not swept.
    fn sweep_board(&mut self, board: &str, repos: &[String], files: &[String]) -> bool {
        let since = self.dir.join("since").join(board);
        let hp = agent_core::prefixes::harness_prefixes();
        if hp.is_empty() {
            self.fail(
                &format!("{board}: no harness notices (agent-ask harness-prefixes gave none: the table is empty, or the binary is older than the verb)"),
                &format!("{board}: harness-prefixes table missing or empty"),
            );
            return false;
        }
        let marks = fs::read_to_string(&since).unwrap_or_default();
        let all = new_messages(files, &marks, hp);
        // Oldest first up to ASK_SWEEP_MSG_BYTES: what does not fit is past the watermarks this
        // call moves, so the next run reads it.
        let (msgs, cut) = cap(all, self.msg_bytes);
        if cut > 0 {
            say(&format!("{board}: {cut} messages wait for the next run"));
        }
        if msgs.is_empty() {
            return true;
        }
        self.msgs += msgs.len();
        let Some(types) = self.row_types(board) else {
            return false;
        };
        self.asked += 1;
        let prompt = prompt_of(board, &msgs, repos, &types);
        let Some(out) = self.ask_model(board, &prompt) else {
            return false;
        };
        for a in answers(&out) {
            let (sheet, row) = row_text(&a, &msgs);
            if sheet {
                self.file_row(true, board, &row, Some("upkeep"));
            } else {
                self.file_row(false, board, &row, None);
            }
        }
        if self.dry {
            return true;
        }
        let _ = fs::create_dir_all(self.dir.join("since"));
        save_marks(&since, &marks, &msgs);
        true
    }

    /// The row types the grammar's one home names, read once a run; None after saying why, since
    /// with none the model would file any word.
    fn row_types(&mut self, board: &str) -> Option<String> {
        if self.types.is_none() {
            let got = run(&["notes", "row", "types"], &Opt::quiet());
            let t = got.out.trim_end_matches('\n').to_string();
            if got.ok() && !t.is_empty() {
                self.types = Some(t);
            }
        }
        if self.types.is_none() {
            self.fail(
                &format!(
                    "{board}: notes row types failed (an old notes? notes-bootstrap --build-only)"
                ),
                &format!("{board}: notes row types failed"),
            );
        }
        self.types.clone()
    }

    /// The model's reply, run in an empty directory with the prompt on stdin (a board's open rows
    /// outgrow the kernel's 128 KiB cap on one argument), or None after saying why it gave none.
    fn ask_model(&mut self, board: &str, prompt: &str) -> Option<String> {
        let Some(wd) = scratch() else {
            let m = format!("{board}: no scratch dir for the model call");
            self.fail(&m, &m);
            return None;
        };
        // An empty directory, so no repo's Stop hook answers in place of the model.
        let mut words: Vec<&str> = self.cmd.iter().map(String::as_str).collect();
        words.push("-p");
        let input = format!("{prompt}\n");
        let got = run(
            &words,
            &Opt {
                stdin: Some(&input),
                quiet: true,
                cwd: Some(&wd),
                ..Opt::default()
            },
        );
        drop(wd);
        match got.code {
            0 => {}
            EX_BUDGET => {
                self.stopped = true;
                let m = format!("{board}: stopped at its budget");
                say(&m);
                self.why(&m);
                return None;
            }
            rc => {
                let m = format!("{board}: model call failed (exit {rc})");
                self.fail(&m, &m);
                return None;
            }
        }
        if !got.out.lines().any(|l| l == START) {
            self.fail(
                &format!("{board}: model returned no answer block"),
                &format!("{board}: the model returned no answer block"),
            );
            return None;
        }
        Some(got.out)
    }

    /// One row within the run's cap; false when not filed. An open twin already on the board
    /// (`ptask add` exit 3) counts as filed, and 4 sent it to the outbox, where inbox-triage files
    /// it. Every row is a want by the `ask` channel, so the notes writer stamps #requested. `why` is
    /// the priority reason (priority-reasons.tsv) for a row whose text names its own #low.
    fn file_row(&mut self, sheet: bool, board: &str, text: &str, why: Option<&str>) -> bool {
        if self.filed >= self.max {
            self.over += 1;
            return false;
        }
        self.filed += 1;
        if self.dry {
            println!("would file [{board}] {text}");
            return true;
        }
        let mut words = vec!["notes", "ptask", board];
        if !sheet {
            words.extend(["--owner", "agent"]);
        }
        words.extend(["add", "--want", "ask"]);
        if let Some(w) = why {
            words.extend(["--why", w]);
        }
        words.push(text);
        matches!(run(&words, &Opt::silent()).code, 0 | 3 | 4)
    }
}

/// The first non-empty string `cwd` among the transcript's first lines.
fn cwd_of(f: &Path) -> Option<String> {
    let mut r = BufReader::new(fs::File::open(f).ok()?);
    let mut buf = Vec::new();
    for _ in 0..CWD_LINES {
        buf.clear();
        if r.read_until(b'\n', &mut buf).ok()? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        if let Some(v) = json::parse(&line) {
            if let (Value::Obj(_), Value::Str(c)) = (&v, v.at("cwd")) {
                return Some(c.clone()).filter(|c| !c.is_empty());
            }
        }
    }
    None
}

/// A project's own `field`, else the one value every project under it shares, else "":
/// `agent-core project`'s inherited read (`.dotfiles` has no type of its own, but both its projects
/// are infra).
fn inherited(reg: &project_map::Registry, p: &str, field: &str) -> String {
    // A tracker field as `jq -r` prints a scalar; none when unset, false, null or not a scalar.
    let own = |n: &str| -> Option<String> {
        let v = reg.tracker(n)?.get(field)?;
        if v.is_null() || v.as_bool() == Some(false) || v.is_object() || v.is_array() {
            return None;
        }
        Some(v.as_str().map_or_else(|| v.to_string(), String::from))
    };
    if let Some(v) = own(p).filter(|v| !v.is_empty()) {
        return v;
    }
    let vals: BTreeSet<String> = reg.lab_names(p).iter().filter_map(|n| own(n)).collect();
    match vals.len() {
        1 => vals.into_iter().next().unwrap_or_default(),
        _ => String::new(),
    }
}

/// `date -u -d "-LOOKBACK min" +%FT%T`: the oldest timestamp read.
fn lookback_floor(now: i64) -> String {
    let z = clock::utc_z(now - (LOOKBACK_MIN * 60) as i64);
    z.trim_end_matches('Z').to_string()
}

/// Where `file`'s messages are read from: its last watermark in `marks` when that is inside the
/// lookback, else the lookback's start.
/// Every human message in `files` newer than its watermark in `marks`, or than the lookback.
fn new_messages(files: &[String], marks: &str, hp: &[String]) -> Vec<Msg> {
    let floor = lookback_floor(clock::now_f64() as i64);
    let mut all = Vec::new();
    for f in files {
        let from = from_of(marks, f, &floor);
        let body = fs::read(f).unwrap_or_default();
        all.extend(human_messages(
            f,
            &String::from_utf8_lossy(&body),
            &from,
            hp,
        ));
    }
    all
}

/// The model's prompt for one board: its messages once each, its open rows, the PRs merged since
/// the oldest message, the row types and the board's systems.
fn prompt_of(board: &str, msgs: &[Msg], repos: &[String], types: &str) -> String {
    let mut seen = BTreeSet::new();
    let text: Vec<&str> = msgs
        .iter()
        .map(|m| m.text.as_str())
        .filter(|t| seen.insert(*t))
        .collect();
    let mut rows = String::new();
    for words in [
        &["notes", "ptask", board, "--owner", "agent", "list"][..],
        &["notes", "ptask", board, "list"],
        &["notes", "ptask", board, "epics"],
    ] {
        rows.push_str(&run(words, &Opt::quiet()).out);
    }
    let open_rows = open_rows(&rows);
    let oldest: String = msgs[0].ts.chars().take(10).collect();
    let prs = merged_titles(repos, &format!("{oldest}T00:00:00Z"));
    format!(
        "## Messages ({board})\n{}\n\n## Open rows\n{open_rows}\n\n## Merged PRs\n{prs}\n\n## Row types\n{types}\n\n## Systems\n{}",
        text.join("\n"),
        systems_of(board)
    )
}

/// The newest message read is each file's watermark; one older than the lookback is dropped.
fn save_marks(since: &Path, marks: &str, msgs: &[Msg]) {
    let new: Vec<(&str, &str)> = msgs
        .iter()
        .map(|m| (m.file.as_str(), m.ts.as_str()))
        .collect();
    let merged = merge_marks(marks, &new, &lookback_floor(clock::now_f64() as i64));
    agent_core::files::report_write(since, agent_core::files::replace(since, merged));
}

fn from_of(marks: &str, file: &str, floor: &str) -> String {
    let t = marks
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            (f.next() == Some(file)).then(|| f.next().unwrap_or("").to_string())
        })
        .next_back()
        .unwrap_or_default();
    if t.as_str() > floor {
        t
    } else {
        floor.to_string()
    }
}

/// What the human typed after `from` in one transcript's `body`, line by line, so one bad line (a
/// session killed mid-write) does not hide the messages after it. Tool results, harness notices
/// and injected text are not the human's.
fn human_messages(file: &str, body: &str, from: &str, hp: &[String]) -> Vec<Msg> {
    let mut out = Vec::new();
    for line in body.split('\n') {
        let Some(v) = json::parse(line) else { continue };
        if !matches!(v, Value::Obj(_))
            || v.at("type").as_str() != Some("user")
            || v.at("isSidechain").truthy()
            || v.at("isMeta").truthy()
        {
            continue;
        }
        let Value::Str(ts) = v.at("timestamp") else {
            continue;
        };
        if ts.as_str() <= from {
            continue;
        }
        let Some(text) = content_text(v.at("message").at("content")) else {
            continue;
        };
        let text = text.trim_start();
        if text.is_empty()
            || text.starts_with('<')
            || text.starts_with("Base directory")
            || text.contains("system-reminder")
            || hp.iter().any(|p| text.starts_with(p.as_str()))
        {
            continue;
        }
        let head: String = text.chars().take(MSG_CHARS).collect();
        out.push(Msg {
            file: file.to_string(),
            ts: ts.clone(),
            text: json::quote(&head),
        });
    }
    out
}

/// A message's text: a string as it is, an array's text parts joined by a space, none for a tool
/// result or any other shape.
fn content_text(c: &Value) -> Option<String> {
    match c {
        Value::Str(s) => Some(s.clone()),
        Value::Arr(items) => {
            if items
                .iter()
                .any(|i| i.at("type").as_str() == Some("tool_result"))
            {
                return None;
            }
            let mut parts = Vec::new();
            for i in items
                .iter()
                .filter(|i| i.at("type").as_str() == Some("text"))
            {
                parts.push(match i.at("text") {
                    Value::Str(s) => s.clone(),
                    Value::Null => String::new(),
                    Value::Obj(_) | Value::Arr(_) => return None,
                    other => other.to_json(),
                });
            }
            Some(parts.join(" "))
        }
        _ => None,
    }
}

/// The messages oldest first, as many as fit in `max` (each counted as its JSON text and a
/// newline), and how many did not.
fn cap(mut msgs: Vec<Msg>, max: usize) -> (Vec<Msg>, usize) {
    msgs.sort_by(|a, b| (&a.ts, &a.file, &a.text).cmp(&(&b.ts, &b.file, &b.text)));
    let (mut n, mut cut, mut kept) = (0, 0, Vec::new());
    for m in msgs {
        n += m.text.chars().count() + 1;
        if n > max {
            cut += 1;
        } else {
            kept.push(m);
        }
    }
    (kept, cut)
}

/// The board's open rows, the fourth field of each listed line, cut to its head.
fn open_rows(listed: &str) -> String {
    let rows: Vec<&str> = listed
        .lines()
        .map(|l| {
            let f = if l.contains('\t') {
                l.split('\t').nth(3).unwrap_or("")
            } else {
                l
            };
            head_bytes(f, OPEN_ROW_CHARS)
        })
        .collect();
    rows.join("\n").trim_end_matches('\n').to_string()
}

/// `cut -c1-N` as GNU cut does it (bytes), floored to a char boundary so the text stays UTF-8.
fn head_bytes(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let mut i = n;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    &s[..i]
}

/// The titles of the PRs merged since `since`, from the PR store (its --since is "updated since",
/// so merged_at is filtered here). The key is the forge the repo lands on, not origin: home-config
/// has no origin, and a Forgejo-canonical clone's origin may be its GitHub mirror. A repo the store
/// cannot answer for adds no titles and is said, so the model's "already merged" list is short,
/// never silently so.
fn merged_titles(repos: &[String], since: &str) -> String {
    let (hosts, state) = (Hosts::from_env(), remote::state_dir());
    let map = PathBuf::from(env_or(
        "SO_PROJECT_MAP",
        &agent_core::session::home()
            .join(".config/shared-hooks/project-map.json")
            .to_string_lossy(),
    ));
    let ss = schedules::program();
    let mut titles = Vec::new();
    for r in repos {
        if !Path::new(r).is_dir() {
            continue;
        }
        let Some(key) = remote::checkout_store_key(r, &hosts, &state, &map) else {
            say(&format!(
                "{r}: no remote on the forge it lands on, its merged PRs are not read"
            ));
            continue;
        };
        let got = run(
            &[&ss, "prs", &key, "--state", "merged", "--since", since],
            &Opt::quiet(),
        );
        match (got.code, json::parse(&got.out)) {
            (0, Some(Value::Arr(prs))) => titles.extend(merged_since(&prs, since)),
            _ => say(&format!(
                "{key}: the PR store cannot answer, its merged PRs are not read"
            )),
        }
    }
    titles.join("\n")
}

/// The titles of the store rows merged at or after `since`.
fn merged_since(prs: &[Value], since: &str) -> Vec<String> {
    prs.iter()
        .filter(|p| p.at("merged_at").as_str().is_some_and(|m| m >= since))
        .map(|p| match p.at("title") {
            Value::Str(t) => t.clone(),
            other => other.to_json(),
        })
        .collect()
}

/// The board's system ids, the area vocabulary its rows are filed in:
/// `<board>: <id>, <id> (also: <alias>=<id>, ...)`, or "" when `project-stage-check --list` names none.
fn systems_of(board: &str) -> String {
    systems_line(
        board,
        &run(&["project-stage-check", board, "--list"], &Opt::quiet()).out,
    )
}

fn systems_line(board: &str, listed: &str) -> String {
    let (mut ids, mut al) = (String::new(), String::new());
    for l in listed.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let id = f[0];
        if !ids.is_empty() {
            ids.push_str(", ");
        }
        ids.push_str(id);
        for a in f.get(2).unwrap_or(&"").split(',').filter(|a| !a.is_empty()) {
            if !al.is_empty() {
                al.push_str(", ");
            }
            al.push_str(&format!("{a}={id}"));
        }
    }
    if ids.is_empty() {
        return String::new();
    }
    if al.is_empty() {
        format!("{board}: {ids}")
    } else {
        format!("{board}: {ids} (also: {al})")
    }
}

/// The printable ASCII of `s` with no `#` (a row's tags are ours to write), cut to `n`.
fn ascii(s: &str, n: usize) -> String {
    s.chars()
        .filter(|c| (' '..='~').contains(c) && *c != '#')
        .take(n)
        .collect()
}

/// The lines between ASK-SWEEP-START and ASK-SWEEP-END, as `sed -n '/START/,/END/p' | sed '1d;$d'`
/// takes them, parsed; a line that is not a row with a quote is skipped.
fn answers(out: &str) -> Vec<Answer> {
    let mut lines = Vec::new();
    let mut inside = false;
    for l in out.lines() {
        if inside {
            lines.push(l);
            inside = l != END;
        } else if l == START {
            lines.push(l);
            inside = true;
        }
    }
    if !lines.is_empty() {
        lines.remove(0);
    }
    lines.pop();
    lines.into_iter().filter_map(answer).collect()
}

fn answer(line: &str) -> Option<Answer> {
    let v = json::parse(line.trim_matches([' ', '\t']))?;
    let (Value::Obj(_), Value::Str(row), Value::Str(quote)) = (&v, v.at("row"), v.at("quote"))
    else {
        return None;
    };
    let row = ascii(row, ROW_CHARS);
    if row.is_empty() {
        return None;
    }
    let tier = match v.at("tier") {
        Value::Null | Value::Bool(false) => 3.0,
        t => t.as_f64().map_or(0.0, f64::floor),
    };
    let tier = if (1.0..=3.0).contains(&tier) {
        tier as u8
    } else {
        3
    };
    let size = match v.at("size") {
        Value::Str(s) if matches!(s.as_str(), "S" | "M" | "L") => s.chars().next().unwrap_or('L'),
        _ => 'L',
    };
    let yes = |k: &str| matches!(v.at(k), Value::Bool(true)) || v.at(k).as_str() == Some("true");
    Some(Answer {
        row,
        quote: ascii(quote, QUOTE_CHARS),
        tier,
        size,
        human_only: yes("human_only"),
    })
}

/// The row an answer files, and whether it goes on the human's sheet: its text, the day the quoted
/// message was sent (else the newest message's), the quote, and its tags.
fn row_text(a: &Answer, msgs: &[Msg]) -> (bool, String) {
    let q = a.quote.to_ascii_lowercase();
    let asked = msgs
        .iter()
        .find(|m| !q.is_empty() && m.text.to_lowercase().contains(&q))
        .or_else(|| msgs.iter().max_by(|x, y| x.ts.cmp(&y.ts)))
        .map(|m| m.ts.chars().skip(5).take(5).collect::<String>())
        .unwrap_or_default();
    if a.human_only {
        return (
            true,
            format!("{}; asked {asked} \"{}\" #low", a.row, a.quote),
        );
    }
    let tags = format!("#tier/{} #size/{}", a.tier, a.size.to_ascii_lowercase());
    (
        false,
        format!("{}; asked {asked} \"{}\" {tags}", a.row, a.quote),
    )
}

/// The watermarks after a board's call: the old ones and the newest message of each file, the
/// latest per file, none older than `floor`, sorted.
fn merge_marks(old: &str, new: &[(&str, &str)], floor: &str) -> String {
    let mut t: BTreeMap<String, String> = BTreeMap::new();
    let pairs = old
        .lines()
        .map(|l| {
            let mut f = l.split('\t');
            (f.next().unwrap_or(""), f.next().unwrap_or(""))
        })
        .chain(new.iter().copied());
    for (f, ts) in pairs {
        if ts > floor && t.get(f).is_none_or(|cur| ts > cur.as_str()) {
            t.insert(f.to_string(), ts.to_string());
        }
    }
    t.iter().map(|(f, ts)| format!("{f}\t{ts}\n")).collect()
}

/// A fresh empty directory for the model call under TMPDIR, removed when dropped, so a panic or an
/// early return leaves none behind: the model must run in an empty directory.
fn scratch() -> Option<RunDir> {
    RunDir::new("ask-sweep").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(file: &str, ts: &str, text: &str) -> Msg {
        Msg {
            file: file.into(),
            ts: ts.into(),
            text: json::quote(text),
        }
    }

    #[test]
    fn the_answer_block_is_the_lines_between_its_marks() {
        let out = "chat\nASK-SWEEP-START\n{\"row\":\"add a #slide\",\"quote\":\"a slide\",\"tier\":1.7,\"size\":\"S\"}\nnot json\n{\"row\":\"\",\"quote\":\"x\"}\n{\"row\":\"r\"}\nASK-SWEEP-END\n{\"row\":\"after\",\"quote\":\"q\"}\n";
        let a = answers(out);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].row, "add a slide");
        assert_eq!((a[0].tier, a[0].size, a[0].human_only), (1, 'S', false));
    }

    #[test]
    fn an_unclosed_block_loses_its_last_line_as_sed_does() {
        let out =
            "ASK-SWEEP-START\n{\"row\":\"one\",\"quote\":\"q\"}\n{\"row\":\"two\",\"quote\":\"q\"}";
        let rows: Vec<String> = answers(out).into_iter().map(|a| a.row).collect();
        assert_eq!(rows, ["one"]);
    }

    #[test]
    fn a_bad_tier_or_size_reads_as_the_largest() {
        for (tier, size) in [
            ("\"2\"", "\"s\""),
            ("0", "1"),
            ("4", "null"),
            ("null", "\"XL\""),
        ] {
            let line = format!("{{\"row\":\"r\",\"quote\":\"q\",\"tier\":{tier},\"size\":{size}}}");
            let a = answer(&line).unwrap();
            assert_eq!((a.tier, a.size), (3, 'L'), "{line}");
        }
    }

    #[test]
    fn tags_name_tier_and_size_and_a_human_job_goes_to_the_sheet() {
        let msgs = [
            msg("f", "2026-12-27T10:00:00Z", "please add A Slide"),
            msg("f", "2026-12-28T10:00:00Z", "other"),
        ];
        let mut a =
            answer(r#"{"row":"add a slide","quote":"a slide","tier":2,"size":"S"}"#).unwrap();
        assert_eq!(
            row_text(&a, &msgs),
            (
                false,
                "add a slide; asked 12-27 \"a slide\" #tier/2 #size/s".into()
            )
        );
        a.quote = "nowhere".into();
        a.human_only = true;
        assert_eq!(
            row_text(&a, &msgs),
            (true, "add a slide; asked 12-28 \"nowhere\" #low".into())
        );
    }

    #[test]
    fn ascii_drops_hashes_and_non_ascii_and_cuts() {
        assert_eq!(ascii("a#b\u{e9}c\nd", 3), "abc");
    }

    #[test]
    fn watermarks_keep_the_latest_per_file_inside_the_lookback() {
        let old =
            "a\t2026-12-27T00:00:00Z\nb\t2026-01-01T00:00:00Z\nc\t2026-12-27T05:00:00Z\nbad\n";
        let new = [("a", "2026-12-28T01:00:00Z"), ("c", "2026-12-27T01:00:00Z")];
        assert_eq!(
            merge_marks(old, &new, "2026-12-26T00:00:00"),
            "a\t2026-12-28T01:00:00Z\nc\t2026-12-27T05:00:00Z\n"
        );
        assert_eq!(
            from_of(old, "a", "2026-12-26T00:00:00"),
            "2026-12-27T00:00:00Z"
        );
        assert_eq!(
            from_of(old, "b", "2026-12-26T00:00:00"),
            "2026-12-26T00:00:00"
        );
        assert_eq!(
            from_of(old, "z", "2026-12-26T00:00:00"),
            "2026-12-26T00:00:00"
        );
    }

    #[test]
    fn only_the_humans_new_words_are_messages() {
        let hp = vec!["[harness]".to_string()];
        let body = [
            r#"{"type":"user","timestamp":"2026-12-28T02:00:00Z","message":{"content":"  add a swing"}}"#,
            r#"{"type":"user","trunc"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":[{"type":"text","text":"one"},{"type":"text","text":"two"}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":[{"type":"tool_result","content":"x"}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","isMeta":true,"message":{"content":"meta"}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","isSidechain":true,"message":{"content":"side"}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-28T03:00:00Z","message":{"content":"model"}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":"<command-name>x"}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":"Base directory for this skill"}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":"a system-reminder here"}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":"[harness] notice"}}"#,
            r#"{"type":"user","timestamp":"2026-12-28T03:00:00Z","message":{"content":"   "}}"#,
            r#"{"type":"user","timestamp":"2026-12-27T00:00:00Z","message":{"content":"before the mark"}}"#,
        ]
        .join("\n");
        let got = human_messages("f", &body, "2026-12-28T00:00:00Z", &hp);
        let texts: Vec<&str> = got.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["\"add a swing\"", "\"one two\""]);
    }

    #[test]
    fn the_cap_keeps_the_oldest_and_counts_the_rest() {
        let msgs = vec![
            msg("f", "3", "ccc"),
            msg("f", "1", "aaa"),
            msg("f", "2", "b"),
        ];
        let (kept, cut) = cap(msgs, 10);
        let ts: Vec<&str> = kept.iter().map(|m| m.ts.as_str()).collect();
        assert_eq!((ts, cut), (vec!["1", "2"], 1));
    }

    #[test]
    fn open_rows_are_the_fourth_field_cut_to_their_head() {
        let long = "x".repeat(100);
        let listed = format!("1\t2\t3\tfirst row\t5\nno tabs here\na\tb\n1\t2\t3\t{long}\n");
        let got = open_rows(&listed);
        assert_eq!(
            got,
            format!("first row\nno tabs here\n\n{}", "x".repeat(90))
        );
    }

    #[test]
    fn systems_name_ids_and_their_aliases() {
        assert_eq!(systems_line("b", ""), "");
        assert_eq!(systems_line("b", "web\tdoc\t\tWeb\n"), "b: web");
        assert_eq!(
            systems_line("b", "web\tdoc\tsite,www\tWeb\napi\tdoc\t\tApi\n"),
            "b: web, api (also: site=web, www=web)"
        );
    }

    #[test]
    fn merged_titles_keep_what_merged_since() {
        let prs = json::parse(r#"[{"title":"new","merged_at":"2999-01-01T00:00:00Z"},{"title":"old","merged_at":"2000-01-01T00:00:00Z"},{"title":"open"}]"#).unwrap();
        assert_eq!(merged_since(prs.items(), "2026-12-26T00:00:00Z"), ["new"]);
    }

    fn sweep(s: &fleet_base::test_util::Scratch, max: usize) -> Sweep {
        Sweep {
            dir: s.0.join("sweep"),
            transcripts: s.0.join("none"),
            max,
            msg_bytes: 1000,
            quiet_min: 0,
            cmd: vec![],
            dry: true,
            filed: 0,
            over: 0,
            asked: 0,
            fault: false,
            stopped: false,
            read: 0,
            unread: 0,
            msgs: 0,
            no_board: BTreeSet::new(),
            whys: vec![],
            types: None,
        }
    }

    #[test]
    fn a_run_files_no_more_rows_than_its_cap_and_counts_the_rest() {
        let s = fleet_base::test_util::Scratch::new("sweep-cap");
        let mut w = sweep(&s, 1);
        assert!(w.file_row(false, "demo", "one", None));
        assert!(!w.file_row(false, "demo", "two", None));
        assert_eq!((w.filed, w.over), (1, 1));
    }

    #[test]
    fn a_sweep_with_no_transcripts_is_a_fault_named_once() {
        let s = fleet_base::test_util::Scratch::new("sweep-none");
        let mut w = sweep(&s, 1);
        assert!(w.transcripts().is_empty());
        assert!(w.transcripts().is_empty());
        w.why("");
        assert!(w.fault);
        assert_eq!(w.whys, ["no transcripts dir"]);
    }
}
