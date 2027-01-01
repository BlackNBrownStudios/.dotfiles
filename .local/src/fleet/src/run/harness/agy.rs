//! agy: the role as an `agy -p` call (the Antigravity CLI, headless). agy has no headless write
//! boundary of its own (it wrote outside its workspace with no prompt, measured on 1.5.13), so it
//! runs only inside a lane sandbox, under srt with a cleared env. agy bills the AI Pro plan, so its
//! calls.jsonl lines carry tokens and no cost_usd: MAX_CALLS_HOUR binds it.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use super::{explain, made, named, prompt, record, run_group, Held};
use crate::run::Call;
use fleet_base::json::{self, Value};

/// One argv string is capped at 128 KiB, and agy takes its prompt only as -p's value.
const PROMPT_MAX: usize = 120_000; // limit(fact): the kernel's 128 KiB cap on one argv string

/// The run's dir (srt settings and the jail's TMPDIR, outside the jail) and its settings file,
/// removed when the run ends.
pub(crate) struct Jail {
    runs: PathBuf,
    settings: PathBuf,
}

impl Drop for Jail {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.settings);
    }
}

pub(super) fn supports(call: &Call) -> Result<(), String> {
    let r = &call.role;
    if call.sandbox.is_none() {
        return Err("agy runs only in a lane sandbox (it has no headless write boundary); set the role's or runner's SANDBOX.".into());
    }
    if r.write == "no" || r.bash == "no" {
        return Err(
            "role denies writes or bash; agy cannot remove its write or shell tools for one run."
                .into(),
        );
    }
    // --settings refuses disabledTools, the one key that would turn its subagents off.
    if r.task == "no" {
        return Err("role denies subagents; agy has no per-run switch for them.".into());
    }
    if r.mcp != "inherit" {
        eprintln!(
            "agentctl-run: note - ROLE_MCP='{}' is not enforceable per-run on agy;\n  its server set comes from 'agy mcp list'.",
            r.mcp
        );
    }
    Ok(())
}

/// The newest modification time in `p`'s tree, symlinks not followed (as find does).
fn newest(p: &Path) -> Option<SystemTime> {
    let m = std::fs::symlink_metadata(p).ok()?;
    let mut t = m.modified().ok();
    if m.is_dir() {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            t = t.max(newest(&e.path()));
        }
    }
    t
}

/// Empty `dir`, the jail's TMPDIR, of finished runs' entries. Every agy run on this host shares it
/// and nothing else empties it: 194 MB sat in it on 2026-12-20 (ar-10961). A run is capped at the
/// harness's timeout_min (180), so an entry with nothing modified in TMP_KEEP_H hours is a
/// finished run's.
pub(crate) fn tmp_prune(dir: &Path) {
    prune_older(dir, TMP_KEEP_H);
}

/// The hours an idle tmp entry is kept.
const TMP_KEEP_H: u64 = 24; // mechanism: well past the harness's 180 min run cap, so only a finished run's entry goes

fn prune_older(dir: &Path, hours: u64) {
    let Some(cut) = SystemTime::now().checked_sub(Duration::from_secs(hours * 3600)) else {
        return;
    };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if newest(&p).is_some_and(|t| t <= cut) {
            let _ = match e.file_type() {
                Ok(t) if t.is_dir() => std::fs::remove_dir_all(&p),
                _ => std::fs::remove_file(&p),
            };
        }
    }
}

/// Remove each `srt-run.<pid>.<nonce>` in `runs` whose pid no longer runs. Jail's Drop removes a
/// run's own file, but a SIGKILLed run never drops it (ar-12224). srt gives no signal once it has
/// read the file, so it cannot go earlier; the next run sweeps it instead. A reused pid keeps a dead
/// run's file until that process ends, which is safe: only a running owner's file is ever kept.
fn settings_sweep(runs: &Path) {
    for e in std::fs::read_dir(runs).into_iter().flatten().flatten() {
        let name = e.file_name();
        let pid = name
            .to_str()
            .and_then(|n| n.strip_prefix("srt-run."))
            .and_then(|r| r.split_once('.'))
            .and_then(|(pid, _)| pid.parse::<i32>().ok());
        if pid.is_some_and(|p| !fleet_base::signals::running(p)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Build the srt settings once, before the run: the profile's, plus agy's binary, its state dir
/// (the login) and the jail's tmp. A missing srt tool or agy refuses.
pub(super) fn sandbox(profile: &Value) -> Result<Held, String> {
    // set-by: a test or a hand run names another agy runs file
    let runs = fleet_base::env_set("AGY_RUNS")
        .map(PathBuf::from)
        .or_else(|| {
            agent_core::store_write_dir!("agy")
                .ok()
                .map(|d| d.join("runs"))
        })
        .ok_or("no agy run dir: the store registry has none (store_dir agy)")?;
    let tmp = runs.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|_| format!("no run dir {}", runs.display()))?;
    tmp_prune(&tmp);
    if let Some(w) = crate::sandbox::srt_refusal() {
        return Err(format!("srt cannot hold it: {w}"));
    }
    let settings = crate::sandbox::agy_settings(profile, Path::new("."), &tmp.to_string_lossy())
        .ok_or_else(|| {
            format!(
                "its srt settings did not build (is {} on PATH?)",
                crate::sandbox::agy_bin()
            )
        })?;
    settings_sweep(&runs);
    let nonce = fleet_base::clock::nanos();
    let file = runs.join(format!("srt-run.{}.{nonce}", std::process::id()));
    // 0600 as mktemp made it: the profile names the jail's paths and allow-lists.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut f| f.write_all(settings.to_json().as_bytes()))
        .map_err(|_| format!("no settings file in {}", runs.display()))?;
    Ok(Held {
        agy: Some(Jail {
            runs,
            settings: file,
        }),
        ..Held::default()
    })
}

/// One reply folded from agy's stream-json events, the shape calls.jsonl reads.
fn fold(lines: &str, schema: bool) -> String {
    let ev: Vec<Value> = lines
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .collect();
    let init = ev.iter().find(|e| e.str_at("event") == "init");
    let r = ev
        .iter()
        .rfind(|e| e.str_at("event") == "result")
        .map_or(Value::Null, |e| e.at("result").clone());
    let u = r.at("usage");
    let n = |k: &str| u.at(k).as_f64().unwrap_or(0.0);
    let sum = |k: &str, by: f64| u.at(k).as_f64().map_or(Value::Null, |v| Value::Num(v + by));
    let response = r.at("response");
    let result = [response, r.at("error")]
        .into_iter()
        .find(|v| v.truthy())
        .cloned()
        .unwrap_or(Value::Str(String::new()));
    let session = match r.str_at("conversation_id") {
        "" => init.map_or(Value::Null, |i| i.at("conversation_id").clone()),
        c => Value::Str(c.into()),
    };
    let mut out = Value::obj(vec![
        ("result", result),
        ("session_id", session),
        ("is_error", Value::Bool(r.str_at("status") != "SUCCESS")),
        (
            "model",
            init.map_or(Value::Null, |i| i.dig(&["init", "model"]).clone()),
        ),
        (
            "usage",
            Value::obj(vec![
                ("input_tokens", sum("input_tokens", -n("cache_read_tokens"))),
                ("output_tokens", sum("output_tokens", n("thinking_tokens"))),
                ("cache_read_input_tokens", u.at("cache_read_tokens").clone()),
            ]),
        ),
    ]);
    if schema {
        let parsed = response.as_str().and_then(json::parse);
        out.put("structured_output", parsed.unwrap_or(Value::Null));
    }
    out.to_json()
}

pub(super) fn exec(call: &Call, held: &Held) -> i32 {
    let mut flags = vec!["--dangerously-skip-permissions".to_string()];
    let model = call.env.get("ANTHROPIC_MODEL");
    if !model.is_empty() {
        flags.extend(["--model".into(), model.clone()]);
    }
    let schema = call.env.get("AGENT_SCHEMA");
    if !schema.is_empty() {
        flags.extend(["--json-schema".into(), schema.clone()]);
    }
    let (input, rest) = prompt(&call.args);
    if input.len() > PROMPT_MAX {
        eprintln!(
            "agentctl-run: the prompt is {} bytes; agy takes it as one argument, capped near 128 KiB.",
            input.len()
        );
        return 2;
    }
    if call.explain {
        return explain("agy", &[flags, rest].concat());
    }
    let Some(jail) = &held.agy else {
        return crate::sandbox::EX_CONFIG;
    };
    // The jail: srt, under a cleared env keeping only the sandbox's env-keep list, so no key or
    // socket reaches agy.
    let tmp = jail.runs.join("tmp");
    let mut cmd = Command::new("srt");
    cmd.env_clear();
    for k in crate::sandbox::ENV_KEEP.split_whitespace() {
        cmd.env(k, call.env.get(k));
    }
    cmd.env("TMPDIR", &tmp)
        .env("CLAUDE_CODE_TMPDIR", &tmp)
        .arg("--settings")
        .arg(&jail.settings)
        .arg("--")
        .arg(crate::sandbox::agy_bin())
        .stdin(Stdio::null());
    let format = if named(call) { "stream-json" } else { "text" };
    cmd.args(["--output-format", format])
        .args(&flags)
        .args(&rest)
        .args(["-p", &input]);
    if named(call) {
        cmd.stderr(Stdio::null());
        let has_schema = !schema.is_empty();
        return record(
            made(call, "agy", model),
            cmd,
            Some(&|out: &str| fold(out, has_schema)),
        );
    }
    run_group(&mut cmd, false).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fold_reads_the_last_result_and_the_init_model() {
        let ev = r#"{"event":"init","conversation_id":"c0","init":{"model":"gemini-3"}}
not json
{"event":"result","result":{"response":"{\"a\":2}","status":"SUCCESS","usage":{"input_tokens":10,"cache_read_tokens":3,"output_tokens":5,"thinking_tokens":2}}}"#;
        let r = json::parse(&fold(ev, true)).unwrap();
        assert_eq!(r.str_at("session_id"), "c0");
        assert_eq!(r.str_at("model"), "gemini-3");
        assert!(!r.at("is_error").truthy());
        assert_eq!(r.dig(&["usage", "input_tokens"]).as_f64(), Some(7.0));
        assert_eq!(r.dig(&["usage", "output_tokens"]).as_f64(), Some(7.0));
        assert_eq!(r.dig(&["structured_output", "a"]).as_f64(), Some(2.0));
        let r = json::parse(&fold("", false)).unwrap();
        assert!(r.at("is_error").truthy());
        assert_eq!(r.str_at("result"), "");
    }

    fn age(p: &Path, hours: u64) {
        let t = SystemTime::now() - Duration::from_secs(hours * 3600);
        std::fs::File::open(p).unwrap().set_modified(t).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agy-prune-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn prune_removes_a_finished_runs_entry_and_keeps_one_with_a_newer_file() {
        let t = scratch("old");
        for d in ["old/nested", "live/nested", ".hidden-old"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        std::fs::write(t.join("old/nested/f"), "x").unwrap();
        std::fs::write(t.join("live/nested/f"), "x").unwrap();
        std::fs::write(t.join("stale-file"), "x").unwrap();
        for p in [
            "old/nested/f",
            "old/nested",
            "old",
            "stale-file",
            ".hidden-old",
            "live/nested",
            "live",
        ] {
            age(&t.join(p), 48);
        }
        std::fs::write(t.join("live/nested/f"), "y").unwrap(); // a run still writing: the newest file decides
        prune_older(&t, TMP_KEEP_H);
        assert!(!t.join("old").exists());
        assert!(!t.join("stale-file").exists());
        assert!(!t.join(".hidden-old").exists());
        assert!(t.join("live/nested/f").is_file());
        assert!(t.is_dir());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_dead_runs_settings_are_swept_and_a_live_ones_kept() {
        let t = scratch("sweep");
        // a pid past pid_max never runs; this test's own pid always does
        let dead = t.join("srt-run.2147483646.1");
        let live = t.join(format!("srt-run.{}.2", std::process::id()));
        let other = t.join("srt-run.notapid");
        for f in [&dead, &live, &other] {
            std::fs::write(f, "{}").unwrap();
        }
        settings_sweep(&t);
        assert!(!dead.exists());
        assert!(live.is_file() && other.is_file());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn prune_keeps_an_entry_inside_the_keep() {
        let t = scratch("keep");
        std::fs::create_dir_all(t.join("recent")).unwrap();
        age(&t.join("recent"), 48);
        prune_older(&t, 72);
        assert!(t.join("recent").is_dir());
        prune_older(&t, TMP_KEEP_H);
        assert!(!t.join("recent").exists());
        std::fs::remove_dir_all(&t).unwrap();
        prune_older(&t, TMP_KEEP_H); // a missing dir is a no-op
    }
}
