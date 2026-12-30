//! agent-propose: what an analysis stream proposes to the human, and the only writer of its store.
//!
//! A proposal is a decision for the human, or for the judge once it goes its TTL unread, so nothing
//! here runs without an accept and no model reads it: the verb is one of the fixed set in [`argv`],
//! applied here. It is not an agent-ask, whose `resume` is a model prompt that runs whatever the
//! answer was. Each record is one JSON line, `<dir>/<id>.json`, its id the first 12 hex digits of
//! the sha256 of its key.

use crate::clock::{epoch_of, now, now_f64, utc_z};
use crate::json::{self, cmp, Value};
use std::cmp::Ordering;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = r#"agent-propose - what an analysis stream proposes to the human, and the only writer of its store.

  add --stream s --project p --verb queue|mem0|none [--arg text] [--why text] [--evidence path|url]
      [--key k] "title"             file a proposal; print its id (the open one when it repeats)
  list [--json] [--status open|asked|accepted|rejected|expired|all] [--stream s]
  show <id> | count
  accept [--by who] <id>            run its verb, then record the decision
  reject [--by who] <id>            record the decision; the verb never runs
  expire [--by who] [<id>]          with an id: close it unasked, as a merged fix did (--by pr:N);
                                    with none: close what passed its window, ask about what passed its expiry, prune
  answered <ask-id>                 decide an expiring proposal by its ask's answer (its run: resume)"#;

/// The statuses `list --status` takes.
const STATUSES: [&str; 6] = ["open", "asked", "accepted", "rejected", "expired", "all"];

/// A failure the caller prints as `agent-propose: <msg>` and exits 1 on (the bash `die`).
type Die = String;

/// What `add` was asked to file, its flags read and checked.
#[derive(Default)]
struct AddArgs {
    stream: String,
    project: String,
    verb: String,
    arg: String,
    why: String,
    evidence: String,
    key: String,
    title: String,
}

impl AddArgs {
    /// The open record for this proposal, filed as `id` at `created`.
    fn record(&self, id: &str, created: &str, expires: &str) -> Value {
        let s = |v: &str| json::text(v);
        Value::obj(vec![
            ("id", s(id)),
            ("stream", s(&self.stream)),
            ("project", s(&self.project)),
            ("title", s(&self.title)),
            ("why", s(&self.why)),
            ("evidence", s(&self.evidence)),
            ("verb", s(&self.verb)),
            ("arg", s(&self.arg)),
            ("key", s(&self.key)),
            ("status", s("open")),
            ("created", s(created)),
            ("expires", s(expires)),
        ])
    }
}

/// `add`'s flags and title; the key defaults to stream/project/title.
fn add_args(args: &[String]) -> Result<AddArgs, Die> {
    let mut a = AddArgs::default();
    let mut i = 0;
    while i < args.len() && args[i].starts_with("--") {
        let flag = args[i].as_str();
        let Some(v) = args.get(i + 1).cloned() else {
            return Err(format!("add: {flag} needs a value"));
        };
        match flag {
            "--stream" => a.stream = v,
            "--project" => a.project = v,
            "--verb" => a.verb = v,
            "--arg" => a.arg = v,
            "--why" => a.why = v,
            "--evidence" => a.evidence = v,
            "--key" => a.key = v,
            _ => return Err(format!("add: unknown flag {flag}")),
        }
        i += 2;
    }
    a.title = args[i..].join(" ");
    if a.stream.is_empty() || a.project.is_empty() || a.title.is_empty() {
        return Err("add needs --stream, --project and a title".into());
    }
    // gate: none
    match a.verb.as_str() {
        "queue" | "mem0" if a.arg.is_empty() => {
            return Err(format!("add: --verb {} needs --arg", a.verb))
        }
        "queue" | "mem0" | "none" => {}
        _ => {
            return Err("add: --verb must be queue, mem0 or none (a row goes through the outbox: notes ptask <project> --owner agent add)".into())
        }
    }
    if a.key.is_empty() {
        a.key = format!("{}/{}/{}", a.stream, a.project, a.title);
    }
    Ok(a)
}

/// `list`'s flags: json or not, the status (open by default) and the stream filter.
fn list_args(args: &[String]) -> Result<(bool, String, String), Die> {
    let (mut as_json, mut status, mut stream) = (false, "open".to_string(), String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => as_json = true,
            "--status" | "--stream" => {
                let v = it
                    .next()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| format!("list: {a} needs a value"))?;
                if a == "--status" {
                    status = v.clone();
                } else {
                    stream = v.clone();
                }
            }
            _ => return Err(format!("list: unknown arg {a}")),
        }
    }
    if !STATUSES.contains(&status.as_str()) {
        return Err(format!("list: no status {status}"));
    }
    Ok((as_json, status, stream))
}

/// The tab-separated lines of `list`: id, status, stream, project, created day, title. 0, or 5
/// with jq's words on stderr when a cell cannot be printed, as the bash's jq exited.
fn print_rows(rows: &[Value]) -> i32 {
    for r in rows {
        let created = match r.at("created") {
            Value::Null => Value::Null,
            Value::Str(c) => json::text(&c.chars().take(10).collect::<String>()),
            v => {
                eprintln!("jq: error: {} cannot be sliced", v.to_json());
                return 5;
            }
        };
        let cells = [
            r.at("id"),
            r.at("status"),
            r.at("stream"),
            r.at("project"),
            &created,
            r.at("title"),
        ]
        .iter()
        .map(|v| json::tsv_cell(v))
        .collect::<Result<Vec<_>, _>>();
        match cells {
            Ok(c) => println!("{}", c.join("\t")),
            Err(e) => {
                eprintln!("jq: error: {e}");
                return 5;
            }
        }
    }
    0
}

/// The store and its settings, read once from the environment.
struct Store {
    dir: PathBuf,
    /// An unread proposal is stale after this many days: dream's block expiry.
    ttl: String,
    /// A decided record is kept this many days, long enough to stop a repeat.
    keep: String,
    /// A stream whose evidence goes stale before the TTL: an open proposal of it filed longer ago
    /// reads as expired and closes with no ask. A ci-failures proposal cites runs, and past the
    /// window ci-failures.py counts (3 days) they no longer say what CI does.
    windows: Windows,
    /// Where an expiring proposal is asked.
    ask_cmd: String,
    /// Where the mem0 verb posts, a lib that reads MEM0_BASE_URL and its key from the private overlay.
    mem0_lib: Option<String>,
}

/// The windows by stream, in the order given; a later one for the same stream wins, as jq's `add`.
type Windows = Vec<(String, f64)>;

/// `AGENT_PROPOSE_WINDOWS` ("stream=days ...") read as jq read it: split on runs of spaces, each
/// `stream=days` with days a number above 0. The error is jq's.
fn parse_windows(w: &str) -> Result<Windows, String> {
    let mut out = Windows::new();
    for part in w.split(' ').filter(|p| !p.is_empty()) {
        let mut it = part.split('=');
        let stream = it.next().unwrap_or("").to_string();
        let days = match it.next() {
            None => {
                return Err(
                    "jq: error (at <unknown>): null (null) cannot be parsed as a number".into(),
                )
            }
            Some(d) => d
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("jq: error (at <unknown>): Cannot parse '{d}' as JSON"))?,
        };
        if days <= 0.0 {
            return Err(format!(
                "jq: error (at <unknown>): {} days",
                Value::Num(days).to_json()
            ));
        }
        out.push((stream, days));
    }
    Ok(out)
}

/// The window of `r`'s stream (`$w[.stream // ""]`), if it has one.
fn window(w: &Windows, r: &Value) -> Option<f64> {
    let s = match r.at("stream") {
        Value::Null | Value::Bool(false) => "",
        Value::Str(s) => s.as_str(),
        _ => return None,
    };
    w.iter().rev().find(|(k, _)| k == s).map(|(_, d)| *d)
}

/// The status a reader sees, so a windowed proposal is expired the moment it passes, before any
/// sweep has written it.
fn state(w: &Windows, r: &Value, now: f64) -> Value {
    if let (Some("open"), Some(d)) = (r.at("status").as_str(), window(w, r)) {
        let cut = utc_z((now - d * 86400.0).floor() as i64);
        if cmp(r.at("created"), &json::text(&cut)) == Ordering::Less {
            return json::text("expired");
        }
    }
    r.at("status").clone()
}

/// The command a verb runs: `Some(vec![])` for one that runs nothing, `None` for a retired verb.
/// mem0 has a line of its own in `apply`: its result is the new memory's id.
fn argv(r: &Value) -> Option<Vec<String>> {
    match r.at("verb").as_str() {
        Some("queue") => Some(
            ["agent-queue", "add", "--project"]
                .iter()
                .map(|s| s.to_string())
                .chain([r.at("project").text()])
                .chain(["--priority", "high", "--"].iter().map(|s| s.to_string()))
                .chain([r.at("arg").text()])
                .collect(),
        ),
        Some("none") => Some(vec![]),
        _ => None,
    }
}

/// What accepting `r` does, as the surfaces show it.
fn does(r: &Value) -> String {
    if r.at("verb").as_str() == Some("mem0") {
        return format!("post to mem0, verbatim: {}", r.at("arg").text());
    }
    match argv(r) {
        None => format!(
            "nothing can run, the {} verb is retired: reject it",
            r.at("verb").text()
        ),
        Some(a) if a.is_empty() => "nothing runs: the decision is recorded".into(),
        Some(a) => a.join(" "),
    }
}

/// `jq .key // "-"` as `-r` prints it.
fn or_dash(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => "-".into(),
        v => v.text(),
    }
}

/// The values of a record file; none when it is unreadable or not JSON.
fn read_values(f: &Path) -> Vec<Value> {
    std::fs::read_to_string(f)
        .ok()
        .and_then(|t| json::slurp(&t, &f.display().to_string()).ok())
        .unwrap_or_default()
}

/// The record a file holds, as a jq reading it alone sees it: its last value, null when none.
fn read_record(f: &Path) -> Value {
    read_values(f).pop().unwrap_or(Value::Null)
}

/// Run a command whose stdout and stderr both land in what it returns, in the order written, as
/// `$(cmd 2>&1)`: its exit code and that text.
fn run_merged(argv: &[String]) -> (i32, String) {
    let Ok((mut r, w)) = std::io::pipe() else {
        return (1, "agent-propose: no pipe for the verb's output".into());
    };
    let child = {
        let Ok(w2) = w.try_clone() else {
            return (1, "agent-propose: no pipe for the verb's output".into());
        };
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]).stdout(w2).stderr(w);
        crate::spawn(&mut cmd)
        // cmd drops here, and with it this process's write ends, so the read below sees the end.
    };
    let mut child = match child {
        Ok(c) => c,
        Err(_) => {
            return (
                127,
                format!("agent-propose: {}: command not found", argv[0]),
            )
        }
    };
    let mut buf = Vec::new();
    let _ = r.read_to_end(&mut buf);
    let rc = child.wait().map_or(1, crate::rc_of);
    (rc, String::from_utf8_lossy(&buf).into_owned())
}

/// The lock a step holds: one writer at a time, so a repeat check and its write, or a decision and
/// its verb, are one step. The file is close-on-exec, so no child keeps the lock.
struct Lock(#[allow(dead_code)] File);

/// An unread proposal is stale after this: dream's block expiry.
const TTL_DAYS: &str = "30"; // limit(fact): dream's block expiry
/// A decided record is kept this long, long enough to stop a repeat.
const KEEP_DAYS: &str = "90"; // limit(fact): long enough to stop a repeat

impl Store {
    fn from_env(dir: PathBuf) -> Result<Store, String> {
        let raw = crate::var_or("AGENT_PROPOSE_WINDOWS", "ci-failures=3");
        let windows = parse_windows(&raw).map_err(|e| {
            format!("AGENT_PROPOSE_WINDOWS is not stream=days ... with days above 0: {raw} ({e})")
        })?;
        Ok(Store {
            dir,
            ttl: TTL_DAYS.to_string(),
            keep: KEEP_DAYS.to_string(),
            windows,
            ask_cmd: crate::var_or("AGENT_PROPOSE_ASK_CMD", "agent-ask"),
            mem0_lib: crate::env_set("AGENT_PROPOSE_MEM0_LIB"),
        })
    }

    /// The record files, in directory order.
    fn files(&self) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return vec![];
        };
        rd.filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".json"))
                    && p.is_file()
            })
            .collect()
    }

    /// Every record, as `cat *.json | jq -s` reads them: an error when one is not JSON.
    fn records(&self) -> Result<Vec<Value>, String> {
        let mut text = String::new();
        for f in self.files() {
            if let Ok(t) = std::fs::read_to_string(&f) {
                text.push_str(&t);
            }
        }
        json::slurp(&text, "the proposal store")
    }

    fn lock(&self) -> Result<Lock, Die> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|_| format!("cannot create {}", self.dir.display()))?;
        let cant = || format!("cannot lock {}", self.dir.display());
        let f = File::create(self.dir.join(".lock")).map_err(|_| cant())?;
        f.lock().map_err(|_| cant())?;
        Ok(Lock(f))
    }

    fn write(&self, id: &str, rec: &Value) -> Result<(), Die> {
        let body = format!("{}\n", rec.to_json());
        agent_core::files::replace(&self.dir.join(format!("{id}.json")), &body)
            .map_err(|_| format!("cannot write {id}"))
    }

    /// The record's path, or the reason there is none.
    fn record(&self, id: &str) -> Result<PathBuf, Die> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!("bad id: {id}"));
        }
        let f = self.dir.join(format!("{id}.json"));
        if !f.is_file() {
            return Err(format!("no proposal {id}"));
        }
        Ok(f)
    }

    fn add(&self, args: &[String]) -> Result<i32, Die> {
        let a = add_args(args)?;
        let _lock = self.lock()?;
        self.sweep()?;
        // A repeat is the open record, or a decision still kept: a rejected idea is not asked again
        // nightly. An expired one was never decided, so it may come back.
        let seen = self.records().unwrap_or_default().into_iter().rfind(|r| {
            r.at("key").as_str() == Some(a.key.as_str())
                && r.at("status").as_str() != Some("expired")
        });
        if let Some(id) = seen.map(|r| r.at("id").clone()) {
            if !matches!(id, Value::Null | Value::Bool(false)) {
                println!("{}", id.text());
            }
            return Ok(0);
        }
        let id = crate::sha256::hex(a.key.as_bytes())[..12].to_string();
        let expires = epoch_of(&format!("+{} days", self.ttl))
            .map(utc_z)
            .unwrap_or_default();
        self.write(&id, &a.record(&id, &utc_z(now()), &expires))?;
        println!("{id}");
        Ok(0)
    }

    fn list(&self, args: &[String]) -> Result<i32, Die> {
        let (as_json, status, stream) = list_args(args)?;
        let all = match self.records() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("jq: error: {e}");
                return Ok(2);
            }
        };
        let t = now_f64();
        let rows: Vec<Value> = all
            .into_iter()
            .filter_map(|mut r| {
                let st = state(&self.windows, &r, t);
                r.put("status", st);
                let keep = (status == "all" || r.at("status").as_str() == Some(status.as_str()))
                    && (stream.is_empty() || r.at("stream").as_str() == Some(stream.as_str()));
                keep.then(|| {
                    let d = does(&r);
                    r.put("does", json::text(&d));
                    r
                })
            })
            .collect();
        let rows = json::sort_by(rows, |r| r.at("created").clone());
        if as_json {
            println!("{}", Value::Arr(rows).to_json());
            return Ok(0);
        }
        Ok(print_rows(&rows))
    }

    fn show(&self, id: &str) -> Result<i32, Die> {
        let f = self.record(id)?;
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        match json::slurp(&text, &f.display().to_string()) {
            Ok(vs) => {
                for v in vs {
                    println!("{}", v.to_pretty());
                }
                Ok(0)
            }
            Err(e) => {
                eprintln!("jq: error: {e}");
                Ok(2)
            }
        }
    }

    fn count(&self) -> i32 {
        match self.records() {
            Ok(rs) => {
                let t = now_f64();
                let n = rs
                    .iter()
                    .filter(|r| state(&self.windows, r, t).as_str() == Some("open"))
                    .count();
                println!("{n}");
                0
            }
            Err(e) => {
                eprintln!("jq: error: {e}");
                2
            }
        }
    }

    /// The verb, and only the fixed set: `Ok` with what the decision records, `Err` with why it
    /// failed. Its stdout and stderr both are the result, as `$(apply 2>&1)` read them.
    fn apply(&self, r: &Value) -> Result<String, String> {
        if r.at("verb").as_str() == Some("mem0") {
            let arg = r.at("arg").text();
            let o = crate::ask::sys::Opt {
                capture_err: true,
                ..Default::default()
            };
            let ran = crate::ask::sys::mem0(self.mem0_lib.as_deref(), &["add", "--", &arg], &o);
            return if ran.ok() {
                Ok(format!(
                    "{}mem0 {}",
                    ran.err,
                    ran.out.trim_end_matches('\n')
                ))
            } else {
                Err(ran.err.trim_end_matches('\n').to_string())
            };
        }
        let Some(argv) = argv(r) else {
            return Err(format!("unknown verb {}", r.at("verb").text()));
        };
        if argv.is_empty() {
            return Ok(String::new());
        }
        let (rc, out) = run_merged(&argv);
        let out = out.trim_end_matches('\n').to_string();
        if rc == 0 {
            Ok(out)
        } else {
            Err(out)
        }
    }

    /// `decide <accepted|rejected|expired> [--by who] <id>`.
    fn decide(&self, status: &str, args: &[String]) -> Result<i32, Die> {
        let (by, rest) = match args.first().map(String::as_str) {
            Some("--by") => match args.get(1).filter(|v| !v.is_empty()) {
                Some(b) => (b.clone(), &args[2..]),
                None => return Err(format!("{status}: --by needs a value")),
            },
            _ => ("human".to_string(), args),
        };
        let id = rest.first().map(String::as_str).unwrap_or("");
        if id.is_empty() {
            return Err(format!("{status}: which proposal? give its id"));
        }
        let f = self.record(id)?;
        let _lock = self.lock()?;
        let mut rec = read_record(&f);
        // One past its window is already expired, but expire by hand may still record its fix
        // (--by pr:N). expire takes an open one only: an asked one waits on the answer to its ask.
        let st = if status == "expired" {
            rec.at("status").text()
        } else {
            state(&self.windows, &rec, now_f64()).text()
        };
        let ok = matches!(
            (status, st.as_str()),
            ("expired", "open") | ("accepted", "open" | "asked") | ("rejected", "open" | "asked")
        );
        if !ok {
            return Err(format!("{id} is already {st}"));
        }
        let mut result = String::new();
        if status == "accepted" {
            // A failed verb leaves it open with the reason, so the accept can be tried again.
            match self.apply(&rec) {
                Ok(r) => result = r,
                Err(e) => {
                    rec.put("error", json::text(&e));
                    self.write(id, &rec)?;
                    return Err(format!("{id}: its accept failed: {e}"));
                }
            }
        }
        rec.put("status", json::text(status));
        rec.put("decided_by", json::text(&by));
        rec.put("decided_at", json::text(&utc_z(now())));
        rec.put("result", json::text(&result));
        if let Value::Obj(kv) = &mut rec {
            kv.retain(|(k, _)| k != "error");
        }
        self.write(id, &rec)?;
        println!("{id} {status}");
        Ok(0)
    }

    /// One gate ask for a proposal that went its TTL unread, which the judge accepts or declines
    /// under its policy like any gate (ar-4765). Its answer comes back through `answered`
    /// (ask-resume runs the `run:` resume with the ask id). Not this caller's session or pane: the
    /// ask is the proposal's, and a sweep may post several. The ask's id, or None when it did not post.
    fn ask_expiring(&self, r: &Value) -> Option<String> {
        let title = r.at("title").text();
        // --options splits on |, and a verb's arg is free text.
        let does = does(r).replace('|', "/");
        let mut q = format!("An unread proposal expires today: {title}?");
        if q.chars().count() > 160 {
            q = format!(
                "An unread proposal expires today: {}...?",
                title.chars().take(110).collect::<String>()
            );
        }
        let context = format!(
            "A proposal is a change the automated {} review suggested for you to accept or reject; this one waited {} days unread. The proposal: {title}. Why: {}. Accept runs: {does}.",
            r.at("stream").text(),
            self.ttl,
            or_dash(r.at("why")),
        );
        let mut cmd = Command::new(&self.ask_cmd);
        for k in [
            "CLAUDE_CODE_SESSION_ID",
            "TMUX",
            "TMUX_PANE",
            "AGENTCTL_NAME",
        ] {
            cmd.env_remove(k);
        }
        cmd.args(["post", "--kind", "gate", "--project"])
            .arg(r.at("project").text())
            .arg("--options")
            .arg(format!(
                "accept={does}|reject=drop it, it is not proposed again"
            ))
            .arg("--context")
            .arg(context)
            .args(["--resume", "run: agent-propose answered", "--"])
            .arg(q)
            .stderr(Stdio::piped());
        // post prints the card and an "end your turn on it" line for the asking session on stderr;
        // the caller (dream's add) is not that session, so only a failure's reason is shown.
        let (ok, out, err) = match crate::output(&mut cmd) {
            Ok(o) => (
                o.status.success(),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            ),
            Err(_) => (
                false,
                String::new(),
                format!("env: '{}': No such file or directory\n", self.ask_cmd),
            ),
        };
        if !ok {
            let lines: Vec<&str> = err.lines().collect();
            for l in &lines[lines.len().saturating_sub(3)..] {
                eprintln!("{l}");
            }
            return None;
        }
        Some(
            out.trim_end_matches('\n')
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .to_string(),
        )
    }

    /// Runs under the lock, and on every add, so a store with no reader still settles its past-due
    /// proposals and they stop counting against the cap. A past-due one is asked, never dropped
    /// unseen (penguin P4, ar-4155): `asked` holds the ask id until the answer decides it, and is
    /// kept until then, so a late answer still finds it. An ask that does not post leaves it open
    /// and past due, so the next sweep tries again. A windowed stream's proposal past its window is
    /// the exception: its evidence went stale, not its question, so it is written expired with no ask.
    /// Prints `<n> asked`, which `add` drops.
    fn sweep(&self) -> Result<usize, Die> {
        let t = now();
        let ts = json::text(&utc_z(t));
        let cut = json::text(
            &epoch_of(&format!("-{} days", self.keep))
                .map(utc_z)
                .unwrap_or_default(),
        );
        let mut n = 0;
        for f in self.files() {
            let Some(mut r) = read_values(&f).pop() else {
                continue;
            };
            let open = r.at("status").as_str() == Some("open");
            if open && state(&self.windows, &r, now_f64()).as_str() == Some("expired") {
                let d = window(&self.windows, &r).unwrap_or(0.0);
                let why = format!(
                    "past the {} window of {} days",
                    r.at("stream").text(),
                    Value::Num(d).to_json()
                );
                r.put("status", json::text("expired"));
                r.put("decided_by", json::text("window"));
                r.put("decided_at", ts.clone());
                r.put("result", json::text(&why));
                self.write(&r.at("id").text(), &r)?;
            } else if open && cmp(r.at("expires"), &ts) == Ordering::Less {
                let id = r.at("id").text();
                match self.ask_expiring(&r).filter(|a| !a.is_empty()) {
                    Some(ask) => {
                        r.put("status", json::text("asked"));
                        r.put("ask", json::text(&ask));
                        r.put("asked_at", ts.clone());
                        self.write(&id, &r)?;
                        n += 1;
                    }
                    None => eprintln!(
                        "agent-propose: {id} is past due and its ask did not post; it stays open"
                    ),
                }
            } else if !matches!(r.at("status").as_str(), Some("open" | "asked"))
                && cmp(r.at("decided_at"), &cut) == Ordering::Less
            {
                let _ = std::fs::remove_file(&f);
            }
        }
        Ok(n)
    }

    /// The `run:` resume of an expiring proposal's ask. accept or reject decides it as whoever
    /// answered it, the judge or the human (an ask with no answered_by is the human's); an answer
    /// naming neither or both leaves it asked and says so. One already decided another way (accept
    /// or reject by hand) is a no-op.
    fn answered(&self, ask: &str) -> Result<i32, Die> {
        if ask.is_empty() {
            return Err("answered needs an ask id".into());
        }
        let mine: Vec<Value> = self
            .records()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.at("ask").as_str() == Some(ask))
            .collect();
        let first = mine
            .iter()
            .find(|r| r.at("status").as_str() == Some("asked"))
            .or(mine.first());
        let word = |v: &Value| match v {
            Value::Null | Value::Bool(false) => String::new(),
            v => v.text(),
        };
        let (id, st) = first.map_or((String::new(), String::new()), |r| {
            (word(r.at("id")), word(r.at("status")))
        });
        if id.is_empty() {
            return Err(format!("no proposal waits on ask {ask}"));
        }
        if st != "asked" {
            println!("{id} already {st}");
            return Ok(0);
        }
        let ask_out = |verb: &str| -> Option<String> {
            let mut cmd = Command::new(&self.ask_cmd);
            cmd.arg(verb).arg(ask).stderr(Stdio::inherit());
            crate::output(&mut cmd)
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        // gate: ap-ruling
        let names = ask_out("answer-names")
            .ok_or_else(|| format!("cannot read the answer to ask {ask}"))?;
        let shown = ask_out("show").ok_or_else(|| format!("cannot read ask {ask}"))?;
        let by = answered_by(&shown);
        // Only a ruling decides it: an answer a session, shepherd or hold gave leaves it asked.
        if by != "human" && by != "judge" {
            return Err(format!(
                "ask {ask} was answered by {by}; {id} stays asked: decide it with agent-propose accept or reject"
            ));
        }
        let names: Vec<&str> = names.trim_end_matches('\n').split('\n').collect();
        let by_args = ["--by".to_string(), by, id.clone()];
        match (names.contains(&"accept"), names.contains(&"reject")) {
            (true, false) => self.decide("accepted", &by_args),
            (false, true) => self.decide("rejected", &by_args),
            (true, true) => Err(format!(
                "ask {ask} names both accept and reject; {id} stays asked: decide it with agent-propose accept or reject"
            )),
            (false, false) => Err(format!(
                "ask {ask} names neither accept nor reject; {id} stays asked: decide it with agent-propose accept or reject"
            )),
        }
    }

    fn expire(&self, args: &[String]) -> Result<i32, Die> {
        if !args.is_empty() {
            return self.decide("expired", args);
        }
        let _lock = self.lock()?;
        println!("{} asked", self.sweep()?);
        Ok(0)
    }
}

/// The first `answered_by:` line's value of an ask's `show`, `human` when it has none.
fn answered_by(show: &str) -> String {
    show.lines()
        .find_map(|l| l.strip_prefix("answered_by:"))
        .map(|v| v.trim_start_matches(' ').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "human".into())
}

pub fn main(args: &[String]) -> i32 {
    let dir = match crate::env_set("AGENT_PROPOSE_DIR") {
        Some(d) => PathBuf::from(d),
        None => match agent_core::store_write_dir!("proposals") {
            Ok(d) => d,
            Err(e) => {
                eprintln!("agent-propose: {e:#}");
                return 2;
            }
        },
    };
    let store = match Store::from_env(dir) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("agent-propose: {e}");
            return 1;
        }
    };
    let verb = args.first().map(String::as_str).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    let arg1 = rest.first().map(String::as_str).unwrap_or("");
    let r = match verb {
        "add" => store.add(rest),
        "list" => store.list(rest),
        "show" => store.show(arg1),
        "count" => Ok(store.count()),
        "accept" => store.decide("accepted", rest),
        "reject" => store.decide("rejected", rest),
        "expire" => store.expire(rest),
        "answered" => store.answered(arg1),
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    r.unwrap_or_else(|e| {
        eprintln!("agent-propose: {e}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(kv: Vec<(&str, &str)>) -> Value {
        Value::obj(kv.into_iter().map(|(k, v)| (k, json::text(v))).collect())
    }

    #[test]
    fn windows_parse_as_jq_did() {
        assert!(parse_windows("").unwrap().is_empty());
        let w = parse_windows("  ci-failures=3  dream=1.5 ").unwrap();
        assert_eq!(
            w,
            vec![("ci-failures".to_string(), 3.0), ("dream".to_string(), 1.5)]
        );
        assert!(parse_windows("ci-failures")
            .unwrap_err()
            .contains("cannot be parsed as a number"));
        assert!(parse_windows("ci-failures=0")
            .unwrap_err()
            .ends_with("0 days"));
        assert!(parse_windows("ci-failures=-2")
            .unwrap_err()
            .ends_with("-2 days"));
        assert!(parse_windows("a=x").is_err());
        // a later one for the same stream wins
        let w = parse_windows("a=1 a=5").unwrap();
        assert_eq!(window(&w, &rec(vec![("stream", "a")])), Some(5.0));
    }

    #[test]
    fn state_expires_a_windowed_open_proposal_past_its_window() {
        let w = parse_windows("ci-failures=3").unwrap();
        let t = 10.0 * 86400.0;
        let old = rec(vec![
            ("stream", "ci-failures"),
            ("status", "open"),
            ("created", utc_z(5 * 86400).as_str()),
        ]);
        let new = rec(vec![
            ("stream", "ci-failures"),
            ("status", "open"),
            ("created", utc_z(8 * 86400).as_str()),
        ]);
        let other = rec(vec![
            ("stream", "dream"),
            ("status", "open"),
            ("created", utc_z(0).as_str()),
        ]);
        let asked = rec(vec![
            ("stream", "ci-failures"),
            ("status", "asked"),
            ("created", utc_z(0).as_str()),
        ]);
        assert_eq!(state(&w, &old, t).as_str(), Some("expired"));
        assert_eq!(state(&w, &new, t).as_str(), Some("open"));
        assert_eq!(state(&w, &other, t).as_str(), Some("open"));
        assert_eq!(state(&w, &asked, t).as_str(), Some("asked"));
        // no stream reads as "", which has no window
        let none = rec(vec![("status", "open"), ("created", utc_z(0).as_str())]);
        assert_eq!(state(&w, &none, t).as_str(), Some("open"));
    }

    #[test]
    fn argv_and_does_name_the_fixed_verbs() {
        let q = rec(vec![
            ("verb", "queue"),
            ("project", "dotfiles"),
            ("arg", "fix it"),
        ]);
        assert_eq!(
            argv(&q).unwrap(),
            [
                "agent-queue",
                "add",
                "--project",
                "dotfiles",
                "--priority",
                "high",
                "--",
                "fix it"
            ]
        );
        assert_eq!(
            does(&q),
            "agent-queue add --project dotfiles --priority high -- fix it"
        );
        let m = rec(vec![("verb", "mem0"), ("arg", "a fact")]);
        assert_eq!(does(&m), "post to mem0, verbatim: a fact");
        let n = rec(vec![("verb", "none")]);
        assert_eq!(argv(&n).unwrap(), Vec::<String>::new());
        assert_eq!(does(&n), "nothing runs: the decision is recorded");
        let old = rec(vec![("verb", "row")]);
        assert!(argv(&old).is_none());
        assert_eq!(
            does(&old),
            "nothing can run, the row verb is retired: reject it"
        );
    }

    #[test]
    fn answered_by_reads_the_first_line_and_defaults_to_human() {
        assert_eq!(
            answered_by("id: x\nanswered_by:  judge\nanswered_by: me\n"),
            "judge"
        );
        assert_eq!(answered_by("id: x\n"), "human");
        assert_eq!(answered_by("answered_by:\n"), "human");
    }
}
