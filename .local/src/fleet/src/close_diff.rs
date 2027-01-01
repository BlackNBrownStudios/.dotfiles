//! fleet-close-diff [--self] <rev-a> <rev-b|path>: every live session whose close verdict differs
//! between two versions of the close flow (the fleet crate's src/sessions/close.rs and the
//! thresholds it reads), read over the same facts: the fleet state document's sessions. Each side is
//! its own `fleet-sessions close --judge`, judging by the settings that version reads. A revision is
//! any git rev of this repo since the entry was ported (P268); a path is a checkout or worktree,
//! built as it is on disk. Each side is compiled (cargo), so a run takes about a minute.
//! Why: bats feeds hand-made rows; this is the same change read over the real fleet.

use fleet_base::json::{self, Value};
use fleet_base::signals;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = "\
fleet-close-diff [--self] <rev-a> <rev-b|path>: every live session whose close verdict differs
between two versions of the close flow (the fleet crate's src/sessions/close.rs and the thresholds it
reads), read over the same facts: the fleet state document's sessions. Each side is its own
`fleet-sessions close --judge`, judging by the settings that version reads. A revision is any git
rev of this repo since the entry was ported (P268); a path is a checkout or worktree, built as it is on
disk. Each side is compiled (cargo), so a run takes about a minute.
--self reads each row as that session asking about itself (close --self, what /wind-down auto
runs). Prints one tab-separated line per changed session: target, bucket, verdict a -> verdict b,
why a -> why b; exit 0 when nothing changed, 1 when something did, 2 on a usage, read or build error.
Every close-flow PR runs it against origin/main and explains each line it prints (fleet-states.md,
\"Changing the close flow\"). A threshold set in the environment overrides both versions'.
";

/// The exit for a usage, read or build error.
const ERROR: i32 = 2; // mechanism: the tool's exit contract
/// The exit when some verdict changed.
const CHANGED: i32 = 1; // mechanism: the tool's exit contract

/// The file that marks a version whose binary reads its own thresholds; one before it took them as
/// flags from the bash beside it.
const DEFAULTS: &str = ".local/src/fleet/src/sessions/defaults.conf";

pub fn main(args: &[String]) -> i32 {
    // A signal is only recorded, so the run stops at its next step and Tmp's drop removes the
    // scratch tree, as the bash's EXIT trap did.
    signals::catch(&[signals::SIGHUP, signals::SIGINT, signals::SIGTERM]);
    let rc = run(args);
    if let Some(n) = signals::caught() {
        return 128 + n;
    }
    match rc {
        Ok(rc) => rc,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("{msg}");
            }
            ERROR
        }
    }
}

/// Err once a signal was caught, so the run unwinds through its drops.
fn go_on() -> Result<(), String> {
    match signals::caught() {
        Some(_) => Err(String::new()),
        None => Ok(()),
    }
}

/// A scratch directory under the cache, gone with the run.
struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tmp {
    fn new() -> Result<Tmp, String> {
        let base = agent_core::paths::cache_home().join("fleet-close-diff");
        let stamp = fleet_base::clock::since_epoch().subsec_nanos();
        let dir = base.join(format!("{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("fleet-close-diff: cannot make {}: {e}", dir.display()))?;
        Ok(Tmp(dir))
    }
}

struct Run {
    repo: PathBuf,
    state: PathBuf,
    tmp: PathBuf,
    own: bool,
}

fn run(args: &[String]) -> Result<i32, String> {
    let (own, args) = match args.first().map(String::as_str) {
        Some("--self") => (true, &args[1..]),
        _ => (false, args),
    };
    if args.len() != 2 {
        eprint!("{USAGE}");
        return Ok(ERROR);
    }
    let live = agent_core::paths::env_path("FLEET_STATE_FILE")
        .unwrap_or_else(|| agent_core::paths::state_home().join("fleet/state.json"));
    let Ok(body) = std::fs::read(&live) else {
        return Err(format!(
            "fleet-close-diff: no state document at {}",
            live.display()
        ));
    };
    let local = fleet_base::checkout::local()?;
    let repo = local.parent().map(Path::to_path_buf).unwrap_or_default();
    let tmp = Tmp::new()?;
    // One copy for both sides: a pass rewrites the document while a side builds, and two reads
    // would report its new facts as verdict changes.
    let state = tmp.0.join("state.json");
    std::fs::write(&state, &body).map_err(|e| format!("fleet-close-diff: {e}"))?;
    let r = Run {
        repo,
        state,
        tmp: tmp.0.clone(),
        own,
    };
    let doc = json::parse(&String::from_utf8_lossy(&body)).unwrap_or_default();
    let va = r.verdicts(&args[0], "a")?;
    let vb = r.verdicts(&args[1], "b")?;
    let lines = diff(&va, &vb);
    let n = json::num(doc.at("sessions").len());
    if lines.is_empty() {
        eprintln!("fleet-close-diff: no verdict changes across {n} sessions");
        return Ok(0);
    }
    let mut out = std::io::stdout().lock();
    for l in &lines {
        let _ = writeln!(out, "{l}");
    }
    eprintln!("fleet-close-diff: {} of {n} sessions change", lines.len());
    Ok(CHANGED)
}

/// One row of a side: `{id: (.session_id // .target), target, bucket, v, why}` as jq made it.
fn row(judged: &Value) -> Value {
    let dash = Value::Str("-".into());
    let close = judged.at("close");
    Value::obj(vec![
        ("id", judged.or("session_id", judged.at("target")).clone()),
        ("target", judged.at("target").clone()),
        ("bucket", judged.at("bucket").clone()),
        ("v", close.or("verdict", &dash).clone()),
        ("why", close.or("why", &dash).clone()),
    ])
}

/// The tab-separated line of each row of `a` whose id `b` has with another verdict or why.
fn diff(a: &[Value], b: &[Value]) -> Vec<String> {
    let by_id: std::collections::HashMap<String, &Value> =
        b.iter().map(|s| (s.at("id").to_json(), s)).collect();
    let mut out = Vec::new();
    for r in a {
        let Some(&s) = by_id.get(&r.at("id").to_json()) else {
            continue;
        };
        let differ = |k: &str| json::cmp(r.at(k), s.at(k)) != std::cmp::Ordering::Equal;
        if !(differ("v") || differ("why")) {
            continue;
        }
        let cells = [
            json::join_cell(r.at("target")),
            json::join_cell(r.at("bucket")),
            format!("{} -> {}", r.at("v").text(), s.at("v").text()),
            format!("{} -> {}", r.at("why").text(), s.at("why").text()),
        ];
        out.push(
            cells
                .iter()
                .map(|c| json::tsv_escape(c))
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    out
}

impl Run {
    /// Whether `side` names a version whose binary reads its own thresholds.
    fn judges_alone(&self, side: &str) -> bool {
        let dir = Path::new(side);
        if dir.is_dir() {
            return dir.join(DEFAULTS).is_file();
        }
        fleet_base::status(
            Command::new("git")
                .arg("-C")
                .arg(&self.repo)
                .args(["cat-file", "-e", &format!("{side}:{DEFAULTS}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .is_ok_and(|s| s.success())
    }

    /// That version's fleet-sessions binary. A path builds in its own target directory and a
    /// revision from a copy of its tree with its own: cargo judges freshness by mtime, so a target
    /// directory shared by two trees can hand back the other one's binary.
    fn build(&self, side: &str, slot: &str) -> Result<PathBuf, String> {
        let cannot = || format!("fleet-close-diff: cannot build {side}");
        let tree = if Path::new(side).is_dir() {
            PathBuf::from(side)
        } else {
            let tree = self.tmp.join(slot);
            std::fs::create_dir_all(&tree).map_err(|_| cannot())?;
            self.extract(side, &tree).map_err(|_| cannot())?;
            go_on()?;
            tree
        };
        let target = tree.join(".local/src/target");
        let cargo = crate::var_or("CARGO", "cargo");
        let manifest = tree.join(".local/src/fleet/Cargo.toml");
        let built = build_in_turn(
            [
                cargo.as_str(),
                "build",
                "--quiet",
                "--locked",
                "--manifest-path",
            ]
            .map(OsStr::new)
            .into_iter()
            .chain([
                manifest.as_os_str(),
                OsStr::new("--bin"),
                OsStr::new("fleet-sessions"),
            ])
            .chain([OsStr::new("--target-dir"), target.as_os_str()]),
        );
        go_on()?;
        if !built {
            return Err(cannot());
        }
        Ok(target.join("debug/fleet-sessions"))
    }

    /// `git -C repo archive rev | tar -x -C tree`.
    fn extract(&self, rev: &str, tree: &Path) -> Result<(), ()> {
        let mut git = fleet_base::spawn(
            Command::new("git")
                .arg("-C")
                .arg(&self.repo)
                .args(["archive", rev])
                .stdin(Stdio::null())
                .stdout(Stdio::piped()),
        )
        .map_err(|_| ())?;
        let out = git.stdout.take().ok_or(())?;
        let tar = fleet_base::status(Command::new("tar").arg("-x").arg("-C").arg(tree).stdin(out));
        let git = git.wait();
        match (tar, git) {
            (Ok(t), Ok(g)) if t.success() && g.success() => Ok(()),
            _ => Err(()),
        }
    }

    /// One row per session the document holds, judged by `side`'s binary.
    fn verdicts(&self, side: &str, slot: &str) -> Result<Vec<Value>, String> {
        if !self.judges_alone(side) {
            return Err(format!(
                "fleet-close-diff: cannot read fleet-sessions at {side}, or it is older than P268"
            ));
        }
        let bin = self.build(side, slot)?;
        let text = std::fs::read_to_string(&self.state).unwrap_or_default();
        let doc = json::parse(&text).unwrap_or_default();
        let unclosed = |s: &Value| {
            let mut s = s.clone();
            s.put("close", Value::Null);
            s.to_json()
        };
        let sessions = doc.at("sessions").items();
        let mut out = Vec::new();
        if !self.own {
            let input: String = sessions.iter().map(|s| unclosed(s) + "\n").collect();
            out.extend(judge(&bin, None, &input, side)?);
        } else {
            for sid in sessions
                .iter()
                .map(|s| s.at("session_id"))
                .filter(|v| v.truthy())
            {
                let sid = sid.text();
                let input: String = sessions
                    .iter()
                    .filter(|s| s.at("session_id").as_str() == Some(sid.as_str()))
                    .map(|s| unclosed(s) + "\n")
                    .collect();
                out.extend(judge(&bin, Some(&sid), &input, side)?);
                go_on()?;
            }
        }
        Ok(out)
    }
}

/// `bin close --judge [sid]` over `input`, each line it prints as a row.
fn judge(bin: &Path, sid: Option<&str>, input: &str, side: &str) -> Result<Vec<Value>, String> {
    let failed =
        |why: String| format!("fleet-close-diff: the judge built from {side} failed: {why}");
    let mut cmd = Command::new(bin);
    cmd.args(["close", "--judge"]);
    if let Some(sid) = sid {
        cmd.arg(sid);
    }
    let mut child = fleet_base::spawn(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()))
        .map_err(|e| failed(e.to_string()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let body = input.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(body.as_bytes());
        });
    }
    let done = child
        .wait_with_output()
        .map_err(|e| failed(e.to_string()))?;
    if !done.status.success() {
        return Err(failed(format!("exit {}", crate::rc_of(done.status))));
    }
    let text = String::from_utf8_lossy(&done.stdout);
    json::slurp(&text, "its output")
        .map(|vs| vs.iter().map(row).collect())
        .map_err(failed)
}

/// A cargo build in its turn and a memory-capped scope, as every build on a shared host runs
/// ([`crate::build`]); its output to stderr, beside this tool's own.
fn build_in_turn<'a>(cmd: impl Iterator<Item = &'a OsStr>) -> bool {
    use crate::build::{self, Ask, Host, Ticket};
    let cmd: Vec<OsString> = cmd.map(OsStr::to_os_string).collect();
    let host = Host::from_env();
    let ask = Ask {
        need: build::TEST_NEED_MB,
        ..Ask::default()
    };
    let Ok(turn) = build::take(&host, &ask, Ticket::Own, &mut |l| {
        eprintln!("fleet-close-diff: {l}")
    }) else {
        return false;
    };
    let Some(mut c) = build::command(&host.argv(&turn, None, &cmd)) else {
        return false;
    };
    c.env("CARGO_PROFILE_DEV_DEBUG", "0")
        .stdin(Stdio::null())
        .stdout(std::io::stderr());
    let built = fleet_base::status(&mut c).is_ok_and(|s| s.success());
    drop(turn);
    built
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_keys_by_target_with_no_session_and_diff_names_each_change() {
        let a = vec![
            row(&json::parse(r#"{"session_id":null,"target":"t1","bucket":"DONE","close":{"verdict":"keep","why":"quiet"}}"#).unwrap()),
            row(&json::parse(r#"{"session_id":"s2","target":"t2","bucket":"DONE","close":{"verdict":"now","why":"done"}}"#).unwrap()),
        ];
        let b = vec![
            row(&json::parse(r#"{"session_id":null,"target":"t1","bucket":"DONE","close":{"verdict":"now","why":"done"}}"#).unwrap()),
            row(&json::parse(r#"{"session_id":"s2","target":"t2","bucket":"DONE","close":{"verdict":"now","why":"done"}}"#).unwrap()),
        ];
        assert_eq!(
            diff(&a, &b),
            vec!["t1\tDONE\tkeep -> now\tquiet -> done".to_string()]
        );
        assert!(diff(&a, &a).is_empty());
    }
}
